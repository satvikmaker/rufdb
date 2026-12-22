"""Circular-reference handling.

Run with `python -m unittest discover -s tests` from `bindings/python`, after
installing the built wheel (`maturin build --release` then `pip install`).

These assert a *catchable* exception. That is the point: unbounded recursion
through `py_to_json` would exhaust the Rust stack and take the interpreter down
with SIGSEGV — no traceback, nothing to except on. A regression here crashes the
test run rather than failing it, which is its own signal.

`json.dumps` raises `ValueError("Circular reference detected")`; the binding
matches that message so the two are interchangeable in an `except` clause.
"""

import json
import os
import tempfile
import unittest

from rufdb_py import RufDb, read_db, write_db


def self_dict():
    o = {}
    o["self"] = o
    return o


def self_list():
    a = []
    a.append(a)
    return a


def indirect():
    a = {}
    a["b"] = {"a": a}
    return a


class CircularReferences(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.mkdtemp()
        self.counter = 0

    def path(self):
        self.counter += 1
        return os.path.join(self.dir, f"{self.counter}.json")

    def test_set_data_rejects_every_shape_of_cycle(self):
        cases = {
            "self-referencing dict": self_dict,
            "self-referencing list": self_list,
            "indirect cycle a -> b -> a": indirect,
            "cycle nested under a key": lambda: {"wrap": self_dict()},
            "cycle nested in a list": lambda: {"l": [1, 2, self_dict()]},
            "cycle nested in a tuple": lambda: (1, self_dict()),
        }
        for name, build in cases.items():
            with self.subTest(name):
                db = RufDb(self.path(), {})
                with self.assertRaisesRegex(ValueError, "[Cc]ircular"):
                    db.set_data(build())

    def test_constructor_rejects_a_circular_default(self):
        with self.assertRaisesRegex(ValueError, "[Cc]ircular"):
            RufDb(self.path(), self_dict())

    def test_update_rejects_a_circular_patch(self):
        db = RufDb(self.path(), {})
        db.write()
        with self.assertRaisesRegex(ValueError, "[Cc]ircular"):
            db.update(self_dict())

    def test_write_db_rejects_a_circular_value(self):
        with self.assertRaisesRegex(ValueError, "[Cc]ircular"):
            write_db(self.path(), self_dict())

    def test_message_matches_json_dumps(self):
        with self.assertRaises(ValueError) as ours:
            write_db(self.path(), self_dict())
        with self.assertRaises(ValueError) as theirs:
            json.dumps(self_dict())
        self.assertEqual(str(ours.exception), str(theirs.exception))

    def test_a_rejected_set_data_leaves_the_database_usable(self):
        path = self.path()
        db = RufDb(path, {"keep": 1})
        db.write()
        with self.assertRaises(ValueError):
            db.set_data(self_dict())
        # The failed conversion must not have half-applied anything.
        db.write()
        self.assertEqual(read_db(path, {}), {"keep": 1})

    def test_shared_references_are_not_cycles(self):
        # The naive fix — refusing any object seen twice — would break this.
        # Only an object that is its own ancestor is a cycle.
        shared = {"v": 1}
        source = {"l": shared, "r": shared, "again": [shared, shared]}
        path = self.path()
        write_db(path, source)
        self.assertEqual(read_db(path, {}), json.loads(json.dumps(source)))

        wide = {f"k{i}": shared for i in range(100)}
        path2 = self.path()
        write_db(path2, wide)
        self.assertEqual(len(read_db(path2, {})), 100)

    def test_deep_but_acyclic_reports_depth_not_a_cycle(self):
        deep = current = {}
        for _ in range(300):
            current["k"] = {}
            current = current["k"]
        with self.assertRaises(ValueError) as caught:
            write_db(self.path(), deep)
        self.assertIn("limit", str(caught.exception))
        self.assertNotIn("ircular", str(caught.exception))


if __name__ == "__main__":
    unittest.main()
