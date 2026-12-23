from os import PathLike
from types import TracebackType
from typing import final

__all__ = ["File"]

@final
class File:
    def __new__(cls, path: str | PathLike[str], durable: bool) -> File: ...
    def read(self) -> str | None: ...
    def write(self, json: str) -> None: ...
    def __enter__(self) -> None: ...
    def __exit__(
        self,
        _type: type[BaseException] | None,
        _value: BaseException | None,
        _traceback: TracebackType | None,
    ) -> None: ...
