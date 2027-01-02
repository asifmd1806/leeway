---
name: dependency-review
description: Triage dependency manifests, lockfiles and SBOM excerpts against the local advisory catalog, without installing or contacting packages.
---

Use only the person's approved prepared manifests, lockfile and SBOM excerpts. No package downloads, registry probing, build scripts, dependency installs or external feed requests.

1. Match manifest and resolved version. Normalize ecosystem, package identity and source; distinguish transitive from direct dependencies and declared from actually pinned versions. Deduplicate identical identities. Record omitted sections and missing lockfiles.
2. Use `vuln_search` and relevant `vuln_get` records only. Compare the actual resolved version with the advisory's ecosystem and affected range. Record source freshness, source identifier and coverage; no match does not establish safety. Do not look up or reproduce exploit artifacts.
3. Distinguish affected component from demonstrated application exposure. Context such as whether the component ships or is used may be unknown.
4. Use a clean counterpart (e.g. a user-supplied lockfile with a documented unaffected version). A matched name with a different ecosystem is a negative control, not an affected package.
5. Recommend an appropriate fixed version if the local advisory supports it, compatibility review, a lockfile update performed through the owner's normal development workflow, and rerun of tests. If no fix is documented, identify the gap and safer compensating control.
6. Report a table of exact versions, advisory match, exposure confidence, recommended action and test required. Mark stale/partial catalog and unverifiable dependency identity separately.

Do not claim a dependency is exploitable merely because a catalog entry exists.
