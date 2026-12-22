from os import PathLike
from types import TracebackType
from typing import final

__all__ = ["Lock", "read_text", "write_text"]

def read_text(path: str | PathLike[str]) -> str | None: ...
def write_text(path: str | PathLike[str], text: str, durable: bool) -> None: ...

@final
class Lock:
    def __new__(cls, path: str | PathLike[str]) -> Lock: ...
    def __enter__(self) -> None: ...
    def __exit__(
        self,
        _type: type[BaseException] | None,
        _value: BaseException | None,
        _traceback: TracebackType | None,
    ) -> None: ...
