// Compiled, never run: `npm run typecheck`.

import { type Adapter, DataFile, JSONFilePreset, JSONFileSyncPreset, Low, Memory } from 'rufdb'
import { TextFile } from 'rufdb/node'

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
const memory: Low<number[]> = new Low(new Memory<number[]>(), [])
const text: Adapter<string> = new TextFile(new URL('file:///tmp/a.txt'))
const lines = new DataFile<string[]>('a.txt', { parse: s => s.split('\n'), stringify: a => a.join('\n') })

const custom: Adapter<number> = { read: async () => null, write: async () => {} }
await new Low(custom, 1).transaction(() => {})

export { count, inferred, lines, memory, text, titles }
