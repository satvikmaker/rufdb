"""Run with `python -m unittest discover tests`, with rufdb installed."""

import json
import os
import signal
import subprocess
import sys
import tempfile
import threading
import time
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

    @unittest.skipIf(os.name == "nt" or os.getuid() == 0, "Unix permissions")
    def test_durable_is_passed_on(self):
        directory = os.path.dirname(self.path)
        self.addCleanup(os.chmod, directory, 0o700)
        # Only a durable write opens the directory, to flush it.
        os.chmod(directory, 0o300)
        rufdb.open(self.path, 1).write()
        with self.assertRaises(PermissionError) as caught:
            rufdb.open(self.path, 1, durable=True).write()
        self.assertEqual(caught.exception.filename, directory)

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

    def test_other_parse_errors_name_the_file_too(self):
        for contents in "1" * 5000, "[" * 1_000_000:
            with self.subTest(contents[0]):
                self.path.write_text(contents)
                with self.assertRaises((ValueError, RecursionError)) as caught:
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
        for stored in None, {"n": 1}:
            with self.assertRaises(ZeroDivisionError), db.transaction() as data:
                data["n"] = 99
                1 / 0
            self.assertEqual(db.data, {"n": 1})
            self.assertEqual(rufdb.open(self.path, None).data, stored)
            db.write()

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

    def test_a_write_waits_for_a_transaction(self):
        db = rufdb.open(self.path, {"n": 0})
        other = rufdb.open(self.path, {"n": 100})
        thread = threading.Thread(target=other.write)
        with db.transaction() as data:
            data["n"] += 1
            thread.start()
            thread.join(0.1)
            self.assertTrue(thread.is_alive())
            # Its own does not.
            db.write()
        thread.join()
        self.assertEqual(self.stored(), {"n": 100})

    @unittest.skipUnless(hasattr(signal, "pthread_kill"), "Unix signals")
    def test_signals_are_handled_while_waiting_for_a_transaction(self):
        db = rufdb.open(self.path, {"n": 0})
        holding, done = threading.Event(), threading.Event()

        def hold():
            with rufdb.open(self.path, {"n": 0}).transaction() as data:
                data["n"] += 1
                holding.set()
                done.wait(10)

        def soon(handler):
            previous = signal.signal(signal.SIGUSR1, handler)
            self.addCleanup(signal.signal, signal.SIGUSR1, previous)
            kill = signal.pthread_kill, (threading.get_ident(), signal.SIGUSR1)
            threading.Timer(0.1, *kill).start()

        def interrupt(*_):
            raise KeyboardInterrupt

        # Released, like the lock, whatever the assertions say.
        thread = threading.Thread(target=hold)
        thread.start()
        self.addCleanup(thread.join)
        self.addCleanup(done.set)
        holding.wait()

        soon(interrupt)
        start = time.monotonic()
        with self.assertRaises(KeyboardInterrupt), db.transaction():
            pass
        self.assertLess(time.monotonic() - start, 5)

        soon(lambda *_: done.set())
        with db.transaction() as data:
            data["n"] += 1
        self.assertEqual(self.stored(), {"n": 2})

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

    @unittest.skipUnless(hasattr(os, "fork"), "Unix processes")
    def test_a_forked_process_does_not_keep_the_lock(self):
        db = rufdb.open(self.path, {"n": 0})
        reader, writer = os.pipe()
        with db.transaction() as data:
            data["n"] += 1
            child = os.fork()
            if child == 0:
                # It has what the parent had open, for as long as it runs.
                os.close(writer)
                os.read(reader, 1)
                os._exit(0)
        done = threading.Thread(target=rufdb.open(self.path, {}).write)
        done.start()
        done.join(5)
        is_free = not done.is_alive()
        os.close(writer)
        os.close(reader)
        self.assertEqual(os.waitpid(child, 0)[1], 0)
        done.join()
        self.assertTrue(is_free)
        self.assertEqual(self.stored(), {"n": 1})

    @unittest.skipUnless(hasattr(os, "fork"), "Unix processes")
    def test_forked_processes_can_write_at_the_same_time(self):
        db = rufdb.open(self.path, {"n": 0})
        db.write()
        children = []
        for _ in range(4):
            child = os.fork()
            if child == 0:
                try:
                    for _ in range(50):
                        db.update(lambda data: None)
                    os._exit(0)
                finally:
                    os._exit(1)
            children.append(child)
        for child in children:
            self.assertEqual(os.waitpid(child, 0)[1], 0)
        self.assertEqual(os.listdir(self.path.parent), ["db.json"])


if __name__ == "__main__":
    unittest.main()
