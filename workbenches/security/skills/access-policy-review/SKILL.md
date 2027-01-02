---
name: access-policy-review
description: Validate expected allow/deny decisions on synthetic role-policy fixtures and supplied own-code policy excerpts.
---

Use `defensive-scope`. Work exclusively from prepared expected/observed policy matrices, source excerpts and synthetic identities/resources. Do not contact live APIs, change privileges, impersonate accounts, or create requests against services.

- Derive the intended matrix from documented roles, resource relationships and operations supplied by the person. Capture deny-by-default behavior and exceptional admin delegation explicitly.
- Compare expected and observed decisions for the same synthetic policy version. Include at least one permitted operation, an unrelated user's denied operation, absent/unknown role denial, and a cross-scope denial if the supplied model has multiple scopes. Record any missing case as a coverage gap; do not invent results.
- Identify a mismatch only where both the policy expectation and observed fixture result are available. Don't infer runtime behavior merely by reading a rule.
- Compare with a clean control under the same synthetic inputs. If policy details or outputs are missing, ask for a redacted fixture result rather than attempt live verification.
- Propose the shared authorization boundary and regression cases; include a legitimate allowed case so a blanket-deny correction cannot pass by breaking functionality.

Use a finding when a specific assertion fails. Record expected/observed, source version, references, control result and remediation. If a source-only review identifies a suspected mismatch with no fixture result, mark partly/not confirmed.
