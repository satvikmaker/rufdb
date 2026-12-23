"""A small JSON database in a file.

>>> import rufdb
>>> db = rufdb.open("db.json", {"posts": []})
>>> db.data["posts"].append({"title": "Hello"})
>>> db.write()
"""

import json
from collections.abc import Callable, Iterator
from contextlib import contextmanager
from copy import deepcopy
from os import PathLike
from typing import Generic, TypeVar, cast

from . import _native

__all__ = ["Database", "open"]

T = TypeVar("T")


class Database(Generic[T]):
    """Your data in memory, and the JSON file it is kept in.

    Create one with `rufdb.open()`. Read and change `data` like the ordinary
    lists and dicts it is made of.
    """

    data: T

    def __init__(
        self, path: str | PathLike[str], default: T, *, durable: bool = False
    ) -> None:
        self._path = path
        self._file = _native.File(path, durable)
        self.data = default
        self.read()

    def read(self) -> None:
        """Load the file. Keeps the current data if there is no file yet."""
        text = self._file.read()
        if text is not None:
            self.data = self._parse(text)

    def write(self) -> None:
        """Replace the file with the data, atomically."""
        self._store(self.data)

    def update(self, change: Callable[[T], object]) -> None:
        """Call `change` with the data, then write it."""
        change(self.data)
        self.write()

    @contextmanager
    def transaction(self) -> Iterator[T]:
        """Read, change and write as one step.

        No other transaction, in this process or another, can come in between:

        >>> with db.transaction() as data:
        ...     data["visits"] += 1

        The block gets the data as it is in the file now, or a copy of `data` if
        there is no file yet. If the block raises, neither the file nor `data`
        changes. In the block, do not use another `Database` of the same file for
        a transaction or a write: that waits for this one, forever.
        """
        with self._file:
            text = self._file.read()
            data = deepcopy(self.data) if text is None else self._parse(text)
            yield data
            self._store(data)
            self.data = data

    def _parse(self, text: str) -> T:
        try:
            return cast(T, json.loads(text))
        except (ValueError, RecursionError) as error:
            error.add_note(f"while reading {self._path}")
            raise

    def _store(self, data: T) -> None:
        # Without `indent`, which makes it several times slower. That is added in
        # the native part.
        text = json.dumps(
            data, ensure_ascii=False, allow_nan=False, separators=(",", ":")
        )
        self._file.write(text)


def open(
    path: str | PathLike[str], default: T, *, durable: bool = False
) -> Database[T]:
    """Open the JSON file at `path`, using `default` if it does not exist yet.

    The file is created by the first write, not by this. With `durable`, every
    write is flushed to the device, so that it survives a power cut; that costs
    a few milliseconds per write, or more, depending on the device.
    """
    return Database(path, default, durable=durable)
