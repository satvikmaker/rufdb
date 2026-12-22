// Runs every example in the documentation and the READMEs, each in an empty
// directory: JavaScript and Python programs, Rust programs, and the output of
// every `$ rufdb` command. Needs the npm package built, the Python package
// installed for `python3` (or $PYTHON), and cargo.

import { execFileSync, spawnSync } from 'node:child_process'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'

const repository = path.dirname(import.meta.dirname)
const python = process.env.PYTHON ?? 'python3'
const scratch = fs.mkdtempSync(path.join(os.tmpdir(), 'examples-'))

const pages = [
  'README.md',
  'bindings/node/README.md',
  'bindings/python/README.md',
  ...fs
    .globSync('website/src/content/docs/**/*.mdx', { cwd: repository })
    .sort()
]

const examples = pages.flatMap(page => {
  const text = fs.readFileSync(path.join(repository, page), 'utf8')
  return [...text.matchAll(/^```(\w+)([^\n]*)\n(.*?)^```$/gms)].map(match => ({
    language: match[1],
    code: match[3],
    where: `${page}:${text.slice(0, match.index).split('\n').length}`
  }))
})

let failures = 0
let count = 0
function check(where, ok, details) {
  count++
  if (ok) return
  failures++
  console.error(`FAILED ${where}\n${details}\n`)
}

const newDirectory = () => fs.mkdtempSync(path.join(scratch, 'run-'))
function run(command, args, cwd, env = {}) {
  return spawnSync(command, args, { cwd, encoding: 'utf8', env: { ...process.env, NODE_ENV: '', ...env } })
}

// JavaScript and Python: one program per example.
for (const { language, code, where } of examples) {
  if (language === 'js' && /^import /m.test(code)) {
    const directory = newDirectory()
    fs.mkdirSync(path.join(directory, 'node_modules'))
    fs.symlinkSync(path.join(repository, 'bindings/node'), path.join(directory, 'node_modules/rufdb'), 'junction')
    fs.writeFileSync(path.join(directory, 'example.mjs'), code)
    const { status, stdout, stderr } = run(process.execPath, ['example.mjs'], directory)
    check(where, status === 0 && !/Assertion failed/.test(stderr), stdout + stderr)
  }
  if (language === 'python') {
    const directory = newDirectory()
    fs.writeFileSync(path.join(directory, 'example.py'), code)
    const { status, stdout, stderr } = run(python, ['example.py'], directory)
    check(where, status === 0, stdout + stderr)
  }
}

// Rust: all of them as the binaries of one crate, which is much faster.
const rust = examples.filter(({ language }) => language === 'rust')
const crate = path.join(scratch, 'crate')
fs.mkdirSync(path.join(crate, 'src/bin'), { recursive: true })
fs.writeFileSync(
  path.join(crate, 'Cargo.toml'),
  `[package]
name = "examples"
version = "0.0.0"
edition = "2024"

[dependencies]
rufdb = { path = ${JSON.stringify(repository)} }
serde = { version = "1", features = ["derive"] }
serde_json = "1"
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
`
)
rust.forEach(({ code }, i) => {
  const visible = code.replace(/^(\s*)# ?(?!\[|!)/gm, '$1')
  fs.writeFileSync(path.join(crate, `src/bin/example${i}.rs`), `#![allow(unused, dead_code)]\n${visible}`)
})
const build = run('cargo', ['build', '--quiet', '--bins', '--keep-going'], crate)
if (build.status !== 0) console.error(build.stderr)
const target = process.env.CARGO_TARGET_DIR ?? path.join(crate, 'target')
rust.forEach(({ where }, i) => {
  const { status, stdout, stderr, error } = run(path.join(target, `debug/example${i}`), [], newDirectory())
  check(where, status === 0, error ? `did not compile: ${error.message}` : stdout + stderr)
})

// The command line: the examples of a page share a directory, and each command
// has to print what the page says.
execFileSync('cargo', ['build', '--quiet', '--features', 'cli', '--bin', 'rufdb'], { cwd: repository, stdio: 'inherit' })
const bin = path.join(process.env.CARGO_TARGET_DIR ?? path.join(repository, 'target'), 'debug')
const PATH = `${bin}${path.delimiter}${process.env.PATH}`
const directories = {}
for (const { language, code, where } of examples) {
  if (language !== 'console') continue
  const directory = (directories[where.split(':')[0]] ??= newDirectory())
  for (const step of code.split(/^\$ /m).slice(1)) {
    const [command, ...expected] = step.trimEnd().split('\n')
    const { stdout, stderr } = run('sh', ['-c', command], directory, { PATH })
    const actual = (stdout + stderr).trimEnd()
    check(`${where}: ${command}`, actual === expected.join('\n'), `printed:\n${actual}`)
  }
}

fs.rmSync(scratch, { recursive: true, force: true })
console.log(`${count - failures} of ${count} examples work`)
process.exitCode = failures ? 1 : 0
