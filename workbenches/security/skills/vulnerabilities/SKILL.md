---
name: vulnerabilities
description: Use Leeway's shared vulnerability reference catalog through its CLI, including lookup, freshness and explicitly authorized metadata changes.
---

The Security catalog is shared by every security project on this computer. It contains public reference metadata
from NVD, reviewed GitHub advisories, CISA KEV, ExploitDB's index, and local entries. It stores reference pointers,
never exploit code, payloads or attack instructions; updating it touches no target. Use the catalog through the
bundled `leeway-security` command in Bash, not by opening its database or parsing feeds yourself. The standalone
terminal command `leeway security` has exactly the same actions and output.

Read-only lookup and freshness:

- `leeway-security status --json` reports each source's count, last successful read (Unix seconds; zero means never),
  partial state and error, and whether a refresh is running.
- `leeway-security search "example-package" --version 1.2 --limit 20 --json` returns matching entries, total,
  matched products, catalog-empty indicator and source status. Use `--severity low` (repeat for more values),
  `--known-exploited` or `--exploit` only as metadata filters. Limit is 1–100, default 20. No full catalog dump.
- `leeway-security get ID --json` returns one record by CVE, GHSA, EDB or local V- id. Read only the records
  relevant to the assessment. With large results, redirect the JSON to a file in the session's permitted folder
  and inspect only the required fields; without `--json`, the CLI prints human-readable text.
- An entry reports what its sources say, not proof that a target is vulnerable. No match is not proof of safety.
  Check product identity, affected range, source date and advisory references; note what you looked up.

Refresh and local changes (only when the person has authorized the action):

- `leeway-security update --json` (alias `refresh`) explicitly reads the four public metadata sources and waits.
  Check status first; if a refresh is already running, do not start another. Exit 0 means every source completed;
  exit 1 means an error, refused concurrent refresh or incomplete source (including throttled/partial GitHub).
  Inspect the returned per-source state, retain previous successful data, and report incomplete freshness honestly.
  Do not silently retry or schedule refreshes.
- `leeway-security add --input change.json --json` creates local reference metadata.
- `leeway-security edit --input change.json --json` updates an existing id. Use `--input -` to read JSON from
  stdin instead of a file. Inspect the record first; only change the fields requested. Existing fields and notes
  not addressed by the change stay intact. The catalog records the current chat as the writer.
- The JSON object accepts `id` (required for edit, optional CVE for add), `title`, `summary`, `severity`,
  `cvss`, `affected` (objects containing product, optional vendor, version or start/end range and fixed version),
  `references` (public advisory links), `exploits` (public index pointers only), and `notes`.
  A new local entry needs an affected product and a title or summary. Never add exploit code, payloads or instructions.
- In JSON mode, read/search/write errors produce an `error` object and exit 1; successful read or write exits 0.
  Invalid command syntax exits 2. Refresh returns status even on partial reads. `leeway-security --help` lists actions;
  `leeway-security search --help` lists filters.

The Bash sandbox and approval policy still apply. If the bundled helper cannot be created, try the same standalone `leeway security` command only if installed on PATH.
If neither is available or sandbox/network policy denies the operation, report the specific blocker and ask through the usual
approval mechanism when authorized. Do not bypass controls, change feed addresses, use raw SQL, or fetch directly.
