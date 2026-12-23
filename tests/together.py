"""Several languages with one file, at the same time.

Needs the Python package installed, the Node.js package built, and the command-line
tool, whose path is the argument: `python tests/together.py target/debug/rufdb`.
"""

import json
import subprocess
import sys
import tempfile
from pathlib import Path

import rufdb

ROOT = Path(__file__).resolve().parent.parent
TOOL = str(Path(sys.argv[1]).resolve())
CHANGES = 100

NODE = """
import { JSONFileSync, RufDBSync } from './bindings/node/index.js'
const [path, count] = process.argv.slice(1)
const db = new RufDBSync(new JSONFileSync(path), {})
for (let i = 0; i < count; i++) db.update(data => { data.node++; data.all++ })
"""

PYTHON = """
import sys, rufdb
db = rufdb.open(sys.argv[1], None)
for _ in range(int(sys.argv[2])):
    with db.transaction() as data:
        data["python"] += 1
        data["all"] += 1
"""


def node(script: str, *arguments: str) -> list[str]:
    return ["node", "--input-type=module", "-e", script, *arguments]


def beside(path: Path) -> list[str]:
    return sorted(file.name for file in path.parent.iterdir())


def everybody_counts(path: Path) -> None:
    path.write_text('{"node": 0, "python": 0, "all": 0, "tool": {}}')
    workers = [
        subprocess.Popen(command, cwd=ROOT)
        for command in [
            node(NODE, str(path), str(CHANGES * 20)),
            node(NODE, str(path), str(CHANGES * 20)),
            [sys.executable, "-c", PYTHON, str(path), str(CHANGES)],
        ]
    ]
    for i in range(CHANGES):
        subprocess.run([TOOL, path, "set", f"tool.{i}", "true"], check=True)
    assert [worker.wait() for worker in workers] == [0, 0, 0]

    stored = json.loads(path.read_text())
    counts = CHANGES * 40, CHANGES, CHANGES * 41, CHANGES
    found = stored["node"], stored["python"], stored["all"], len(stored["tool"])
    assert found == counts, f"{found} is not {counts}"


def a_killed_process_leaves_a_journal(path: Path) -> None:
    path.write_text('{"node": 0, "all": 0}')
    script = NODE + "process.kill(process.pid, 'SIGKILL')"
    subprocess.run(node(script, str(path), "3"), cwd=ROOT)
    assert ".db.json.journal" in beside(path), beside(path)
    assert json.loads(path.read_text())["node"] == 0, "it is not in the file yet"

    command = [TOOL, path, "get", "node"]
    assert subprocess.check_output(command, text=True).strip() == "3"
    db = rufdb.open(path, None)
    assert db.data == {"node": 3, "all": 3}, db.data
    with db.transaction() as data:
        data["node"] += 1
    assert json.loads(path.read_text()) == {"node": 4, "all": 3}
    assert ".db.json.journal" not in beside(path), beside(path)


for check in everybody_counts, a_killed_process_leaves_a_journal:
    with tempfile.TemporaryDirectory() as directory:
        check(Path(directory) / "db.json")
    print("ok", check.__name__)
