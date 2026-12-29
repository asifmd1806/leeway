---
name: vulnerabilities
description: Use Leeway's shared vulnerability reference catalog through its bundled helper, including lookup, freshness and explicitly authorized refresh.
---

The Security catalog is shared by every security project on this computer. It contains public reference metadata
from NVD, reviewed GitHub advisories, CISA KEV, ExploitDB's index, and local entries. It stores reference pointers,
never exploit code, payloads or attack instructions; updating it touches no target. Use the catalog through the
bundled `security-catalog` helper in Bash, not by opening its database or parsing feeds yourself.

Read-only lookup and freshness:

- `security-catalog status --json` reports each source's count, last successful read (Unix seconds; zero means never),
  partial state and error, and whether a refresh is running.
- `security-catalog search "example-package" --version 1.2 --limit 20 --json` returns matching entries, total,
  matched products, catalog-empty indicator and source status. Use `--severity low` (repeat for more values),
  `--known-exploited` or `--exploit` only as metadata filters. Limit is 1–100, default 20. No full catalog dump.
- `security-catalog get ID --json` returns one record by CVE, GHSA, EDB or local V- id. Read only the records
  relevant to the assessment. With large results, redirect the JSON to a file in the session's permitted folder
  and inspect only the required fields; without `--json`, the helper prints human-readable text.
- An entry reports what its sources say, not proof that a target is vulnerable. No match is not proof of safety.
  Check product identity, affected range, source date and advisory references; note what you looked up.

Refresh only when the person has authorized the action:

- `security-catalog update --json` (alias `refresh`) explicitly reads the four public metadata sources and waits.
  Check status first; if a refresh is already running, do not start another. Exit 0 means every source completed;
  exit 1 means an error, refused concurrent refresh or incomplete source (including throttled/partial GitHub).
  Inspect the returned per-source state, retain previous successful data, and report incomplete freshness honestly.
  Do not silently retry or schedule refreshes.
- Adding or editing local records is done in the Vulnerabilities panel, not by this helper.
- In JSON mode, read/search errors produce an `error` object and exit 1; successful read exits 0.
  Invalid command syntax exits 2. Refresh returns status even on partial reads. `security-catalog --help` lists actions;
  `security-catalog search --help` lists filters.

The Bash sandbox and approval policy still apply. If the bundled executable is missing, report the blocker and
suggest the Vulnerabilities panel instead. If sandbox/network policy denies the operation, report the specific
blocker and use the usual approval mechanism when authorized. Do not bypass controls, change feed addresses, use raw SQL, or fetch directly.
