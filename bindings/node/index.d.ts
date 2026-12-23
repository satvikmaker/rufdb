import type { PathLike } from 'node:fs'

/** A lock held on an adapter's storage. */
export interface Lock {
  release(): void
}

/** Loads and stores the data of a {@link RufDB}. */
export interface Adapter<T> {
  /** Load the data, or `null` if nothing is stored yet. */
  read: () => Promise<T | null>
  /** Store the data, replacing what was there. */
  write: (data: T) => Promise<void>
  /** Keep other transactions out until the lock is released. */
  lock?: () => Promise<Lock>
}

/** Loads and stores the data of a {@link RufDBSync}. */
export interface SyncAdapter<T> {
  /** Load the data, or `null` if nothing is stored yet. */
  read: () => T | null
  /** Store the data, replacing what was there. */
  write: (data: T) => void
  /** Keep other transactions out until the lock is released. */
  lock?: () => Lock
}

/** `T`, all the way down only to look at. */
export type DeepReadonly<T> = T extends (...args: never) => unknown
  ? T
  : T extends object
    ? { readonly [K in keyof T]: DeepReadonly<T[K]> }
    : T

/**
 * A database: your data, and an adapter that loads and stores it.
 *
 * With a {@link JSONFile}, `update` and `transaction` store only what they
 * change, so they take the same few microseconds however large the file is. With
 * any other adapter, they write all of the data.
 */
export class RufDB<T = unknown> {
  adapter: Adapter<T>
  /** With an adapter that has no type of its own, the data has that of `defaultData`. */
  constructor(adapter: Adapter<null> | Adapter<unknown>, defaultData: T)
  constructor(adapter: Adapter<T>, defaultData: T)
  /**
   * The data as of the last `read`, `update` or `transaction`. Change it in one
   * of the latter two. What is changed here is only stored by `write`.
   */
  get data(): DeepReadonly<T>
  set data(data: T)
  /** Load the stored data. Keeps the current data if nothing is stored yet. */
  read(): Promise<void>
  /** Store all of `data`, replacing what is stored. */
  write(): Promise<void>
  /**
   * Change the stored data as one step. Others can neither change it in the
   * meantime, in this process or another, nor see half of it.
   *
   * `fn` gets the data as it is stored now, or a copy of `data` if nothing is
   * stored yet. If it throws, or storing fails, nothing changes. Do not wait for
   * another change of the same file in it: that waits for this one, forever.
   */
  update(fn: (data: T) => unknown): Promise<void>
  /** Like `update`, and returns what `fn` returns. */
  transaction<R>(fn: (data: T) => R | Promise<R>): Promise<R>
  /**
   * Finish the JSON file, and remove the files beside it. All of that happens by
   * itself about a second after a change, and when the process ends.
   */
  close(): Promise<void>
  [Symbol.asyncDispose](): Promise<void>
}

/** The synchronous counterpart of {@link RufDB}. */
export class RufDBSync<T = unknown> {
  adapter: SyncAdapter<T>
  /** With an adapter that has no type of its own, the data has that of `defaultData`. */
  constructor(adapter: SyncAdapter<null> | SyncAdapter<unknown>, defaultData: T)
  constructor(adapter: SyncAdapter<T>, defaultData: T)
  /**
   * The data as of the last `read`, `update` or `transaction`. Change it in one
   * of the latter two. What is changed here is only stored by `write`.
   */
  get data(): DeepReadonly<T>
  set data(data: T)
  /** Load the stored data. Keeps the current data if nothing is stored yet. */
  read(): void
  /** Store all of `data`, replacing what is stored. */
  write(): void
  /**
   * Change the stored data as one step. Others can neither change it in the
   * meantime, in this process or another, nor see half of it.
   *
   * `fn` gets the data as it is stored now, or a copy of `data` if nothing is
   * stored yet. If it throws, or storing fails, nothing changes. It cannot be an
   * async function: the update would end before it does.
   */
  update<R>(fn: (data: T) => R extends PromiseLike<unknown> ? never : R): void
  /** Like `update`, and returns what `fn` returns. */
  transaction<R>(fn: (data: T) => R extends PromiseLike<unknown> ? never : R): R
  /**
   * Finish the JSON file, and remove the files beside it. All of that happens by
   * itself about a second after a change, and when the process ends.
   */
  close(): void
  [Symbol.dispose](): void
}

/**
 * {@link RufDB} with the behavior of lowdb 7: `data` can be changed anywhere, and
 * `update` stores all of it, whoever changed it.
 */
export class Low<T = unknown> {
  adapter: Adapter<T>
  data: T
  /** With an adapter that has no type of its own, the data has that of `defaultData`. */
  constructor(adapter: Adapter<null> | Adapter<unknown>, defaultData: T)
  constructor(adapter: Adapter<T>, defaultData: T)
  /** Load the stored data. Keeps the current data if nothing is stored yet. */
  read(): Promise<void>
  /** Store the current data. */
  write(): Promise<void>
  /** Change the data, then store it. */
  update(fn: (data: T) => unknown): Promise<void>
  /** Change the stored data as one step. See {@link RufDB.transaction}. */
  transaction<R>(fn: (data: T) => R | Promise<R>): Promise<R>
  /** Wait for the change in progress. */
  close(): Promise<void>
  [Symbol.asyncDispose](): Promise<void>
}

/** The synchronous counterpart of {@link Low}. */
export class LowSync<T = unknown> {
  adapter: SyncAdapter<T>
  data: T
  /** With an adapter that has no type of its own, the data has that of `defaultData`. */
  constructor(adapter: SyncAdapter<null> | SyncAdapter<unknown>, defaultData: T)
  constructor(adapter: SyncAdapter<T>, defaultData: T)
  /** Load the stored data. Keeps the current data if nothing is stored yet. */
  read(): void
  /** Store the current data. */
  write(): void
  /** Change the data, then store it. */
  update(fn: (data: T) => unknown): void
  /** Change the stored data as one step. See {@link RufDBSync.transaction}. */
  transaction<R>(fn: (data: T) => R extends PromiseLike<unknown> ? never : R): R
  close(): void
  [Symbol.dispose](): void
}

export interface FileOptions {
  /**
   * Flush every write to the device, so that it survives a power cut. Costs a
   * few milliseconds per write, or more, depending on the device. If a flush
   * fails, that is an error, but the change stays.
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
  lock(): Promise<Lock>
}

/** The synchronous counterpart of {@link Memory}. */
export class MemorySync<T> implements SyncAdapter<T> {
  read(): T | null
  write(data: T): void
}

/**
 * lowdb 7's way to open the JSON file at `path`, using `defaultData` if it does
 * not exist yet. New code is better off with {@link RufDB}.
 *
 * Keeps the data in memory instead when `NODE_ENV` is `test`.
 */
export function JSONFilePreset<T>(path: PathLike, defaultData: T, options?: FileOptions): Promise<Low<T>>

/** The synchronous counterpart of {@link JSONFilePreset}. */
export function JSONFileSyncPreset<T>(path: PathLike, defaultData: T, options?: FileOptions): LowSync<T>
