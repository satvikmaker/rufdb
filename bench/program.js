// A program that opens a file, adds one to a number in it some times, and ends:
// `program.js <database> <file> <times>`. Prints, as JSON, how many additions
// reported success, and the first error if any did not.

const [name, file, times] = process.argv.slice(2)

const result = { succeeded: 0, error: null }
// Without a name it does nothing, to know what Node.js itself takes.
if (name) {
  const { databases } = await import('./databases.js')
  const { open, updateShared = (db, fn) => db.update(fn) } = databases[name]
  try {
    const db = await open(file)
    for (let i = 0; i < Number(times); i++) {
      try {
        await updateShared(db, data => {
          data.count++
        })
        result.succeeded++
      } catch (error) {
        result.error ??= error.message
      }
    }
  } catch (error) {
    result.error = error.message
  }
}
console.log(JSON.stringify(result))
