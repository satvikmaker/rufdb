"""Type stubs for rufdb — a fast, file-system based JSON database."""

from collections.abc import Mapping, Sequence

# What the database hands back. Mirrors `json_to_py` in src/lib.rs.
JSONValue = None | bool | int | float | str | list["JSONValue"] | dict[str, "JSONValue"]

# What the database accepts. Spelled with the covariant `Sequence`/`Mapping`
# rather than `list`/`dict`, which are invariant: a caller's
# `dict[str, list[int]]` is not a `dict[str, JSONValue]` and would be rejected.
JSONLike = (
    None | bool | int | float | str | Sequence["JSONLike"] | Mapping[str, "JSONLike"]
)

class RufDb:
    """A synchronous JSON file database.

    Example:
        >>> db = RufDb("db.json", {"posts": [], "users": []})
        >>> db.read()
        >>> data = db.get_data()
        >>> data["posts"].append({"id": 1, "title": "Hello"})
        >>> db.set_data(data)
        >>> db.write()
    """

    def __init__(self, path: str, default_data: JSONLike) -> None:
        """Create a new database instance.

        Args:
            path: Path to the JSON file
            default_data: Default data used when file doesn't exist

        Raises:
            TypeError: if it contains a non-JSON type (including `Decimal`,
                `Fraction`, and any non-`str` dict key)
            ValueError: if it contains NaN or +/-Infinity, a reference cycle,
                unpaired surrogates, or nesting past 120 levels
            OverflowError: if it contains an integer wider than 64 bits
        """
        ...

    def read(self) -> None:
        """Read data from the JSON file into memory.

        Raises:
            OSError: if the file cannot be read
            ValueError: if the file is not valid JSON
        """
        ...

    def write(self) -> None:
        """Write the current in-memory data to the JSON file.

        Raises:
            OSError: if the file cannot be written
        """
        ...

    def get_data(self) -> JSONValue:
        """Get the current data as a Python dict/list.

        Returns a **copy**: mutating it does not change the database. Object
        keys come back in sorted order, not the order they were written.
        """
        ...

    def set_data(self, data: JSONLike) -> None:
        """Replace the in-memory data with a new object.

        Does not write to disk; call `write()` for that.

        Raises:
            TypeError: if it contains a non-JSON type (including `Decimal`,
                `Fraction`, and any non-`str` dict key)
            ValueError: if it contains NaN or +/-Infinity, a reference cycle,
                unpaired surrogates, or nesting past 120 levels
            OverflowError: if it contains an integer wider than 64 bits
        """
        ...

    def update(self, patch: JSONLike) -> None:
        """Apply a JSON merge patch (RFC 7396), then write to disk.

        `None` in the patch deletes the corresponding key. A non-object patch
        replaces the data wholesale. If the write fails the in-memory data is
        rolled back, so a failed `update()` leaves the database as it was.

        Raises:
            OSError: if the file cannot be written
            TypeError: if it contains a non-JSON type (including `Decimal`,
                `Fraction`, and any non-`str` dict key)
            ValueError: if it contains NaN or +/-Infinity, a reference cycle,
                unpaired surrogates, or nesting past 120 levels
            OverflowError: if it contains an integer wider than 64 bits
        """
        ...

def read_db(path: str, default_data: JSONLike) -> JSONValue:
    """Read a JSON database file and return its contents.

    Args:
        path: Path to the JSON file
        default_data: Used when the file doesn't exist. Round-trips through
            JSON rather than being handed back untouched, so a tuple comes
            back as a list and object keys come back sorted.

    Raises:
        OSError: if the file exists but cannot be read
        ValueError: if the file is not valid JSON
            TypeError: if it contains a non-JSON type (including `Decimal`,
                `Fraction`, and any non-`str` dict key)
            ValueError: if it contains NaN or +/-Infinity, a reference cycle,
                unpaired surrogates, or nesting past 120 levels
            OverflowError: if it contains an integer wider than 64 bits
    """
    ...

def write_db(path: str, data: JSONLike) -> None:
    """Write data to a JSON database file.

    Args:
        path: Path to the JSON file
        data: Data to write

    Raises:
        OSError: if the file cannot be written
            TypeError: if it contains a non-JSON type (including `Decimal`,
                `Fraction`, and any non-`str` dict key)
            ValueError: if it contains NaN or +/-Infinity, a reference cycle,
                unpaired surrogates, or nesting past 120 levels
            OverflowError: if it contains an integer wider than 64 bits
    """
    ...
