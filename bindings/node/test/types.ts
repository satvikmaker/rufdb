// Compiled, never run: `npm run typecheck`.

import {
  type Adapter,
  DataFile,
  type Format,
  JSONFile,
  JSONFilePreset,
  JSONFileSync,
  JSONFileSyncPreset,
  Low,
  LowSync,
  Memory,
  MemorySync,
  RufDB,
  RufDBSync,
  type SyncAdapter
} from 'rufdb-js'
import { TextFile, TextFileSync } from 'rufdb-js/node'

type Data = { posts: { title: string; views: number }[] }

await using fast = new RufDB<Data>(new JSONFile('db.json', { durable: true }), { posts: [] })
await fast.read()
await fast.update(({ posts }) => posts.push({ title: 'Hello', views: 0 }))
await fast.update(async data => void (data.posts[0].views += 1))
const views: number = await fast.transaction(async data => data.posts[0].views)
const popular: readonly string[] = fast.data.posts.filter(post => post.views > 100).map(post => post.title)
fast.data = { posts: [] }
// @ts-expect-error It would not be stored.
fast.data.posts.push({ title: 'Hello', views: 0 })
// @ts-expect-error The same, further down.
fast.data.posts[0].views++
// @ts-expect-error The default has to match the type.
new RufDB<Data>(new Memory<Data>(), { posts: 'none' })

using fastSync = new RufDBSync(new JSONFileSync<Data>('db.json'), { posts: [] })
fastSync.update(({ posts }) => posts.push({ title: 'Hello', views: 0 }))
fastSync.update(data => {
  data.posts.length = 0
})
const length: number = fastSync.transaction(data => data.posts.length)
// @ts-expect-error The update would end before the function does.
fastSync.update(async data => data.posts.pop())
// @ts-expect-error It needs a sync adapter.
new RufDBSync(new Memory<Data>(), { posts: [] })
const tuple = new RufDBSync(new MemorySync<[string, { n: number }]>(), ['a', { n: 1 }]).data
const first: string = tuple[0]
const anything: any = new RufDBSync<any>(new MemorySync(), {}).data.whatever.it.is
const nothing: unknown = new RufDBSync(new MemorySync<unknown>(), 1).data
new LowSync(new JSONFileSync<Data>('db.json'), { posts: [] }).data.posts.push({ title: 'Hello', views: 0 })

// Without a type on the adapter, it is that of the default.
const typedDefault: Data = { posts: [] }
await new RufDB(new JSONFile('db.json'), typedDefault).update(({ posts }) => posts.push({ title: 'Hello', views: 0 }))
await new RufDB(new Memory(), { visits: 0 }).update(data => data.visits++)
new RufDBSync(new JSONFileSync('db.json'), { visits: 0 }).update(data => data.visits++)
new Low(new JSONFile('db.json'), { visits: 0 }).data.visits++
new LowSync(new MemorySync(), { visits: 0 }).data.visits++
// @ts-expect-error And not `any`.
const wrong: string = new RufDB(new JSONFile('db.json'), { visits: 0 }).data.visits
// @ts-expect-error The adapter has another type than the default.
new RufDB(new JSONFile<{ visits: string }>('db.json'), { visits: 0 })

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

export { anything, count, first, inferred, items, length, lines, memory, nothing, popular, text, titles, views, wide, wideFormat, wideSync }
