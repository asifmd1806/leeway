---
name: vulnerabilities
description: Use the shared vulnerability catalog for evidence-aware assessment, bounded lookups, source freshness and validated local metadata changes.
---

The catalog is shared by every Security project. It combines NVD CVEs, reviewed GitHub advisories, CISA KEV,
ExploitDB index metadata and locally added records. It contains reference information only, never exploit code,
payloads or instructions. Catalog operations never contact the assessment target.

### Look up and assess

- Confirm the product/package identity and version from the assessment evidence. Use `vuln_search` with the
  product or identifier, version and only the filters needed. Start with the default limit (20); refine the
  query instead of dumping the shared catalog (maximum 100 per search).
- For dependency manifests and lockfiles, deduplicate identical package/version pairs and search each distinct
  dependency. Check vendor, ecosystem and affected range; similar names are not proof of a match.
- Read only relevant records with `vuln_get`. Record the identifier, affected range, fixed version, advisory
  reference, source date and assessment evidence. Distinguish source-reported risk from a verified finding.
- No match is not proof of safety. Every search reports each source's last read and any partial coverage,
  errors or in-progress refresh. Check whether that coverage is sufficient for this assessment. A stale or partial
  source can still contain useful entries, but do not claim complete coverage.
- For an empty, stale or incomplete catalog, ask the person to use **Update now** in the Vulnerabilities
  panel if fresher metadata is needed. If a refresh is already running, wait until it finishes before relying
  on coverage. Do not fetch feeds independently, schedule retries or treat `vuln_update` as a feed refresh.

### Maintain local reference metadata

- Treat the SQLite schema, indexes and imported advisory records as read-only. Never issue DDL or raw SQL writes,
  change schema/indexes, or overwrite imported source facts.
- Search first to avoid duplicates. Use `vuln_add` for separate user-defined records; leave the identifier empty
  for a new local record when referring to an existing upstream advisory, and retain that advisory's identifier/link
  in the new record's notes or references. Use the typed tool schema instead of editing the database directly.
- Use `vuln_update` only for an explicitly authorized edit to a user-owned record. Do not use it to apply a local
  overlay to an imported advisory. Preserve source provenance.
- Include the affected product and range, fixed version if known, identifier, severity with evidence and public
  advisory references. Only store public index pointers; never paste exploit code, payloads or attack instructions.
- Only make changes within the person's authorized scope. Read the existing record before updating it; retain
  unrelated notes and source metadata. A supplied affected-range list replaces the existing ranges, so verify
  that it is complete. Unspecified facts should remain unknown rather than guessed.
- For multiple records, make each validated change separately and inspect the returned result. If a change is
  rejected, report its reason and correct that record if appropriate; do not blindly retry or claim all records
  succeeded. Do not bypass the normal permissions or SQLite transaction/validation rules.
- If the person chooses to maintain separate external scripts, recommend the typed tools where possible; their
  scripts should preserve the existing schema, indexes, source provenance and official records. Do not execute
  direct database writes on their behalf.

Record what was looked up, what sources actually support, any coverage limitations, and what still needs
assessment. Use engagement scope and approval rules for any target-related work.
