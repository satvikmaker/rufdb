"""Run with `python -m unittest discover tests`, with rufdb installed."""

import json
import os
import subprocess
import sys
import tempfile
import threading
import unittest
from pathlib import Path

import rufdb


class DatabaseTest(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.path = Path(directory.name) / "db.json"

    def stored(self):
        return json.loads(self.path.read_text(encoding="utf-8"))

    def test_open_uses_the_default_and_creates_nothing(self):
        db = rufdb.open(self.path, {"posts": []})
        self.assertEqual(db.data, {"posts": []})
        self.assertFalse(self.path.exists())

    def test_data_is_live(self):
        db = rufdb.open(str(self.path), {"posts": []})
        db.data["posts"].append({"title": "é", "views": 2**70})
        db.write()
        db.update(lambda data: data["posts"].append(None))
        self.assertEqual(rufdb.open(self.path, {}).data, db.data)

    def test_the_file_is_indented_and_keeps_the_order_of_keys(self):
        rufdb.open(self.path, {"b": "é", "a": [1.5]}).write()
        text = '{\n  "b": "é",\n  "a": [\n    1.5\n  ]\n}'
        self.assertEqual(self.path.read_text(encoding="utf-8"), text)

    def test_read_drops_unwritten_changes(self):
        db = rufdb.open(self.path, {"n": 1})
        db.write()
        db.data["n"] = 2
        db.read()
        self.assertEqual(db.data, {"n": 1})

    def test_missing_directories_are_created(self):
        path = self.path / "a" / "b.json"
        rufdb.open(path, 1).write()
        self.assertEqual(rufdb.open(path, 0).data, 1)

    def test_durable(self):
        rufdb.open(self.path, 1, durable=True).write()
        self.assertEqual(self.stored(), 1)

    @unittest.skipIf(os.name == "nt", "Unix permissions")
    def test_permissions_are_kept(self):
        rufdb.open(self.path, 1).write()
        self.path.chmod(0o600)
        rufdb.open(self.path, 1).write()
        self.assertEqual(self.path.stat().st_mode & 0o777, 0o600)

    def test_os_errors_have_errno_and_filename(self):
        # Windows does not say why it will not read a directory.
        expected = PermissionError if os.name == "nt" else IsADirectoryError
        with self.assertRaises(expected) as caught:
            rufdb.open(self.path.parent, {})
        self.assertIsNotNone(caught.exception.errno)
        self.assertEqual(caught.exception.filename, str(self.path.parent))

    def test_bad_files_are_value_errors(self):
        for contents in b"{not json", b"", b'"\xff"':
            with self.subTest(contents):
                self.path.write_bytes(contents)
                with self.assertRaises(ValueError):
                    rufdb.open(self.path, {})

    def test_json_errors_name_the_file(self):
        self.path.write_text("{")
        with self.assertRaises(json.JSONDecodeError) as caught:
            rufdb.open(self.path, {})
        self.assertIn(str(self.path), caught.exception.__notes__[0])

    def test_data_json_cannot_hold_is_refused_and_the_file_kept(self):
        circular = {}
        circular["self"] = circular
        db = rufdb.open(self.path, {"a": 1})
        db.write()
        for data in circular, {1, 2}, float("nan"), "\ud800":
            with self.subTest(type(data).__name__):
                db.data = data
                with self.assertRaises((TypeError, ValueError)):
                    db.write()
                self.assertEqual(self.stored(), {"a": 1})

    def test_a_transaction_starts_from_the_file(self):
        stale = rufdb.open(self.path, {"n": 0})
        rufdb.open(self.path, {"n": 10}).write()
        with stale.transaction() as data:
            data["n"] += 1
        self.assertEqual(stale.data, {"n": 11})
        self.assertEqual(self.stored(), {"n": 11})

    def test_a_failed_transaction_changes_nothing(self):
        db = rufdb.open(self.path, {"n": 1})
        for _ in "no file yet", "a file":
            with self.assertRaises(ZeroDivisionError), db.transaction() as data:
                data["n"] = 99
                1 / 0
            self.assertEqual(db.data, {"n": 1})
            db.write()
        self.assertEqual(self.stored(), {"n": 1})

    def test_transactions_in_several_threads_take_turns(self):
        def work():
            db = rufdb.open(self.path, {"n": 0})
            for _ in range(25):
                with db.transaction() as data:
                    data["n"] += 1

        threads = [threading.Thread(target=work) for _ in range(4)]
        for thread in threads:
            thread.start()
        for thread in threads:
            thread.join()
        self.assertEqual(self.stored(), {"n": 100})

    def test_transactions_in_several_processes_take_turns(self):
        script = (
            "import sys, rufdb\n"
            "db = rufdb.open(sys.argv[1], {'n': 0})\n"
            "for _ in range(25):\n"
            "    with db.transaction() as data: data['n'] += 1\n"
        )
        command = [sys.executable, "-c", script, str(self.path)]
        workers = [subprocess.Popen(command) for _ in range(4)]
        self.assertEqual([worker.wait() for worker in workers], [0] * 4)
        self.assertEqual(self.stored(), {"n": 100})


if __name__ == "__main__":
    unittest.main()
