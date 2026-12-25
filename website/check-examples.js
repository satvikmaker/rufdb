// Runs every example in the documentation and the READMEs, each in an empty
// directory: JavaScript, TypeScript, Python, Rust and C programs, and every
// `$ rufdb` command. What they print has to be what the page says: the comment
// after a `console.log`, `print`, `println!` or `puts`, or the lines below a command.
// Signatures are not programs, and are in `ts`, `py`, `rs` and `c` blocks.
//
// `node website/check-examples.js python` checks only the pages with `python` in
// their path. Needs Node.js 24, the npm package built, the Python package
// installed for `python3` (or $PYTHON), cargo and a C compiler.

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
].filter(page => page.includes(process.argv[2] ?? ''))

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

// What an example says that it prints, if it says so.
const comments = {
  js: /console\.log\(.*\) \/\/ (.+)$/gm,
  python: /print\(.*\)  # (.+)$/gm,
  rust: /println!\(.*\); \/\/ (.+)$/gm,
  c: /(?:puts|printf)\(.*\); \/\/ (.+)$/gm
}
function checkProgram({ language, code, where }, { status, stdout, stderr, error }) {
  if (error) return check(where, false, `did not run: ${error.message}`)
  const expected = [...code.matchAll(comments[language === 'ts' ? 'js' : language])].map(match => match[1])
  const isRight = expected.length === 0 || stdout.trimEnd() === expected.join('\n')
  check(where, status === 0 && isRight && !/Assertion failed/.test(stderr), stdout + stderr)
}

// JavaScript, TypeScript and Python: one program per example.
const node = path.join(repository, 'bindings/node')
const newProject = () => {
  const directory = newDirectory()
  fs.mkdirSync(path.join(directory, 'node_modules'))
  fs.symlinkSync(node, path.join(directory, 'node_modules/rufdb-js'), 'junction')
  return directory
}
const isProgram = ({ code }) => /^import /m.test(code)
for (const example of examples) {
  const { language, code } = example
  if ((language === 'js' || language === 'ts') && isProgram(example)) {
    const directory = newProject()
    const file = language === 'js' ? 'example.mjs' : 'example.mts'
    // A server would never end.
    fs.writeFileSync(path.join(directory, file), code.replace(/\.listen\(\d+\)/, '.listen(0).unref()'))
    checkProgram(example, run(process.execPath, [file], directory))
  }
  if (language === 'python') {
    const directory = newDirectory()
    fs.writeFileSync(path.join(directory, 'example.py'), code)
    checkProgram(example, run(python, ['example.py'], directory))
  }
}

// Node.js only takes the types out. They have to be right as well.
const typed = examples.filter(example => example.language === 'ts' && isProgram(example))
if (typed.length > 0) {
  const directory = newProject()
  typed.forEach(({ code }, i) => fs.writeFileSync(path.join(directory, `example${i}.mts`), code))
  const { status, stdout, stderr } = run(
    process.execPath,
    [
      path.join(node, 'node_modules/typescript/bin/tsc'),
      ...['--noEmit', '--strict', '--module', 'nodenext', '--target', 'es2023', '--lib', 'esnext'],
      ...['--typeRoots', path.join(node, 'node_modules/@types'), '--types', 'node'],
      ...typed.map((_, i) => `example${i}.mts`)
    ],
    directory
  )
  const where = (_, i) => `the types in ${typed[i].where}`
  check('types', status === 0, stdout.replace(/^example(\d+)\.mts/gm, where) + stderr)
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
if (rust.length > 0 && build.status !== 0) console.error(build.stderr)
const target = process.env.CARGO_TARGET_DIR ?? path.join(crate, 'target')
rust.forEach((example, i) => {
  checkProgram(example, run(path.join(target, `debug/example${i}`), [], newDirectory()))
})

// C: against a library that is built for this.
const c = examples.filter(({ language, code }) => language === 'c' && /^int main/m.test(code))
if (c.length > 0) {
  const library = ['rustc', '--quiet', '--lib', '--features', 'ffi', '--crate-type', 'staticlib', '--', '--print', 'native-static-libs']
  const built = run('cargo', library, repository, { CARGO_TERM_COLOR: 'never' })
  const needs = built.stderr.match(/native-static-libs: (.*)/)?.[1].split(' ') ?? []
  const directory = path.join(process.env.CARGO_TARGET_DIR ?? path.join(repository, 'target'), 'debug')
  for (const example of c) {
    const project = newDirectory()
    fs.writeFileSync(path.join(project, 'example.c'), example.code)
    const strict = ['-Wall', '-Wextra', '-Werror', `-I${path.join(repository, 'include')}`]
    const compiled = run('cc', [...strict, 'example.c', path.join(directory, 'librufdb.a'), ...needs, '-o', 'example'], project)
    checkProgram(example, compiled.status === 0 ? run('./example', [], project) : compiled)
  }
}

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
