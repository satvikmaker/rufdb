# The comparison with lowdb

Measures rufdb, lowdb 7 and lowdb 8 in a container, for the tables in the [README](../README.md#how-it-compares) and on the [website](https://satvikmaker.github.io/rufdb/docs/project/comparison/).

```sh
docker build -f bench/Dockerfile -t rufdb-bench .
docker run --rm --network none --volume "$PWD/results:/results" rufdb-bench
```

It takes about a quarter of an hour, on a machine that should do nothing else meanwhile. It prints a table, and writes `results/comparison.json`. `--env ROUNDS=1` is enough to try it out.

## How it measures

- **Always the same software.** The images of Node.js and Rust are pinned by their digest, and lowdb by its lock file. rufdb is built from this checkout.
- **A process for every measurement**, so that none can have an influence on how V8 compiles the code of another, or on how much garbage there is.
- **A warm-up** of a second or 20,000 calls, which does not count. Then 50,000 calls or two seconds that do.
- **Nine rounds, each in another order.** If the machine is slower for a moment, that hits all databases in turn. The result is the median of the nine medians, and the report has the lowest and the highest, too.
- **Every result is checked.** After the measurement, the file is opened again and has to have every change.
- **A real disk.** The files are on a volume, not in the file system of the container, and not in memory.
- **Each database as its documentation says.** None is asked to survive a power cut, because only rufdb can. `rufdb durable` shows what that costs.

What it cannot do is predict your numbers. They depend on the processor, the disk, and the shape of the data. What should hold elsewhere is the order of magnitude, and how the times grow with the size of the file.

## Publish new results

Copy `comparison.json` to `website/src/data/comparison.json`, and the output of `node bench/summary.js website/src/data/comparison.json` to the README.
