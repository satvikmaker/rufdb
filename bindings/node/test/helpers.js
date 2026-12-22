import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'

const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'rufdb-'))
// Not `after()`: at the top level that can run between two awaited tests.
process.on('exit', () => fs.rmSync(directory, { recursive: true, force: true }))

let count = 0
export const temporaryFile = () => path.join(directory, `${count++}.json`)
export const readJSON = file => JSON.parse(fs.readFileSync(file, 'utf8'))
