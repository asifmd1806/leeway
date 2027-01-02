---
name: engagement
description: Help the person define a local defensive-review engagement and explicitly name prepared permitted inputs.
---

The engagement is the person's `engagement.md` in the selected local workspace; use the Engagement panel.
Ask the person to set authority, source version, objectives, time constraints, specific inputs and exclusions.
Do not edit authorization yourself, expand from discovered references, or test real systems.

Example (invented files only):

```markdown
# Northwind own-code review

Owner: Northwind · Source: prepared snapshot v3

## How we engage

Local defensive review of the owner's redacted source snapshot and synthetic fixtures. No execution or network.

## Targets

- review/policy.rs (source)
- review/policy.diff (diff)
- review/manifest.json (manifest)
- review/sbom.json (sbom)
- review/config.txt (config)
- review/expected.json (fixture)
- review/clean.json (fixture)
- review/redacted-events.txt (log-export)

## Out of scope

- review/excluded

## Rules

Redacted input only; record evidence and gaps. No live changes.
```

Keep the exact, unique `## Targets` and `## Out of scope` headings, even if the exclusion list is empty.
Use exact, undecorated workspace-relative file names without spaces in the Targets bullets. No wildcards, linked files,
folder-wide permission, absolute paths or hidden credential folders. A listed exclusion wins. The local
review tool limits text files to 256 KiB and excerpts to 120 lines. Ask for small reviewed extracts where needed.
The parser enforces the named file boundary; it cannot certify legal authority, data redaction or the
person's intent. Confirm those separately, and pause when missing.
