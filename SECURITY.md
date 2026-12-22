# Security policy

## Reporting a vulnerability

**Please don't open a public issue.** Report it privately through GitHub: [**Report a vulnerability**](https://github.com/satvikmaker/rufdb/security/advisories/new). Only you and the maintainer can see the report.

Include the package and version, what an attacker can do, and the smallest program that shows it. If the report is confirmed, the fix is released first and the advisory published after it, with credit to you unless you'd rather not be named.

## Supported versions

All packages share one version number. Security fixes go into the newest 2.x release.

## What counts

These are vulnerabilities:

- a JSON file, or data passed to rufdb, that crashes the program instead of causing an error;
- a write that changes a file other than the database, its lock file and its own temporary file;
- the contents of a database being readable, even for a moment, by someone its permissions keep out;
- memory errors in the C library, when it is used as its header says.

These are not:

- files so large that they do not fit in memory;
- several programs losing each other's changes when they do not use transactions, which is [documented](https://satvikmaker.github.io/rufdb/docs/guides/transactions/).
