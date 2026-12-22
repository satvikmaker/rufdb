// A program that adds one to a counter, many times: `increment.js <database>
// <file> <times>`. Prints, as JSON, how many additions reported success, and
// the first error if any did not.

import { databases } from './databases.js'

const [name, file, times] = process.argv.slice(2)

const result = { succeeded: 0, error: null }
try {
  const db = await databases[name].open(file, { count: 0 })
  for (let i = 0; i < Number(times); i++) {
    try {
      await db.change(data => data.count++)
      result.succeeded++
    } catch (error) {
      result.error ??= error.message
    }
  }
} catch (error) {
  result.error = error.message
}
console.log(JSON.stringify(result))
