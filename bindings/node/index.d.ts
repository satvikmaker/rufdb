import type { PathLike } from 'node:fs'

/** A lock held on an adapter's storage. */
export interface Lock {
  release(): void
}

/** Loads and stores the data of a {@link Low}. */
export interface Adapter<T> {
  /** Load the data, or `null` if nothing is stored yet. */
  read: () => Promise<T | null>
  /** Store the data, replacing what was there. */
  write: (data: T) => Promise<void>
  /** Keep other transactions out until the lock is released. */
  lock?: () => Promise<Lock>
}

/** Loads and stores the data of a {@link LowSync}. */
export interface SyncAdapter<T> {
  /** Load the data, or `null` if nothing is stored yet. */
  read: () => T | null
  /** Store the data, replacing what was there. */
  write: (data: T) => void
  /** Keep other transactions out until the lock is released. */
  lock?: () => Lock
}

/** A database: your data in memory, and an adapter that loads and stores it. */
export class Low<T = unknown> {
  adapter: Adapter<T>
  data: T
  constructor(adapter: Adapter<T>, defaultData: T)
  /** Load the stored data. Keeps the current data if nothing is stored yet. */
  read(): Promise<void>
  /** Store the current data. */
  write(): Promise<void>
  /** Change the data, then store it. */
  update(fn: (data: T) => unknown): Promise<void>
  /**
   * Read, change and store as one step. The adapter's `lock` keeps other
   * transactions out, in this process or another. Of the adapters in this
   * package, only the file ones have it.
   *
   * `fn` gets the data as it is stored now, or a copy of `data` if nothing is
   * stored yet. If it throws, or storing fails, neither the storage nor `data`
   * changes. A transaction inside another one on the same file waits for it
   * forever.
   */
  transaction<R>(fn: (data: T) => R | Promise<R>): Promise<R>
}

/** The synchronous counterpart of {@link Low}. */
export class LowSync<T = unknown> {
  adapter: SyncAdapter<T>
  data: T
  constructor(adapter: SyncAdapter<T>, defaultData: T)
  /** Load the stored data. Keeps the current data if nothing is stored yet. */
  read(): void
  /** Store the current data. */
  write(): void
  /** Change the data, then store it. */
  update(fn: (data: T) => unknown): void
  /**
   * Read, change and store as one step. The adapter's `lock` keeps other
   * transactions out, in this process or another. Of the adapters in this
   * package, only the file ones have it.
   *
   * `fn` gets the data as it is stored now, or a copy of `data` if nothing is
   * stored yet. If it throws, or storing fails, neither the storage nor `data`
   * changes. It cannot be an async function: the transaction would end before it
   * does. A transaction inside another one on the same file waits for it forever.
   */
  transaction<R>(fn: (data: T) => R extends PromiseLike<unknown> ? never : R): R
}

export interface FileOptions {
  /**
   * Flush every write to the device, so that it survives a power cut. Costs a
   * few milliseconds per write.
   */
  durable?: boolean
}

export interface Format<T> {
  parse: (text: string) => T
  stringify: (data: T) => string
}

/** Keeps a string in a file, as is. Every write replaces the file atomically. */
export class TextFile implements Adapter<string> {
  constructor(path: PathLike, options?: FileOptions)
  read(): Promise<string | null>
  write(text: string): Promise<void>
  lock(): Promise<Lock>
}

/** The synchronous counterpart of {@link TextFile}. */
export class TextFileSync implements SyncAdapter<string> {
  constructor(path: PathLike, options?: FileOptions)
  read(): string | null
  write(text: string): void
  lock(): Lock
}

/** Keeps data in a file in any text format. */
export class DataFile<T> implements Adapter<T> {
  constructor(path: PathLike, options: Format<T> & FileOptions)
  read(): Promise<T | null>
  write(data: T): Promise<void>
  lock(): Promise<Lock>
}

/** The synchronous counterpart of {@link DataFile}. */
export class DataFileSync<T> implements SyncAdapter<T> {
  constructor(path: PathLike, options: Format<T> & FileOptions)
  read(): T | null
  write(data: T): void
  lock(): Lock
}

/** Keeps data in a JSON file, indented by two spaces. */
export class JSONFile<T> extends DataFile<T> {
  constructor(path: PathLike, options?: FileOptions)
}

/** The synchronous counterpart of {@link JSONFile}. */
export class JSONFileSync<T> extends DataFileSync<T> {
  constructor(path: PathLike, options?: FileOptions)
}

/** Keeps a copy of the data in memory. */
export class Memory<T> implements Adapter<T> {
  read(): Promise<T | null>
  write(data: T): Promise<void>
}

/** The synchronous counterpart of {@link Memory}. */
export class MemorySync<T> implements SyncAdapter<T> {
  read(): T | null
  write(data: T): void
}

/**
 * Open the JSON file at `path`, using `defaultData` if it does not exist yet.
 *
 * Keeps the data in memory instead when `NODE_ENV` is `test`.
 */
export function JSONFilePreset<T>(path: PathLike, defaultData: T, options?: FileOptions): Promise<Low<T>>

/** The synchronous counterpart of {@link JSONFilePreset}. */
export function JSONFileSyncPreset<T>(path: PathLike, defaultData: T, options?: FileOptions): LowSync<T>
