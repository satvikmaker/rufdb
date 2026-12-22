"""Check that every manifest has the same version and that it has release notes.

Prints `version=<version>` for the release workflow.
"""

import json
import sys
import tomllib
from pathlib import Path

root = Path(__file__).parent.parent


def cargo(path: str) -> str:
    return tomllib.loads((root / path).read_text())["package"]["version"]


versions = {
    path: cargo(path)
    for path in (
        "Cargo.toml",
        "bindings/node/Cargo.toml",
        "bindings/python/Cargo.toml",
    )
}
package = json.loads((root / "bindings/node/package.json").read_text())
versions["bindings/node/package.json"] = package["version"]

if len(set(versions.values())) != 1:
    sys.exit(f"the versions differ: {versions}")
version = versions["Cargo.toml"]

if not (root / f".github/release-notes/{version}.md").exists():
    sys.exit(f"there is no .github/release-notes/{version}.md")
if f"## {version}" not in (root / "CHANGELOG.md").read_text():
    sys.exit(f"CHANGELOG.md has no section for {version}")

print(f"version={version}")
