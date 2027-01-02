---
name: secure-code-review
description: Review prepared source and pull-request diffs for defensible security findings and minimal corrective changes.
---

Use `defensive-scope` first. Work on reviewed source snapshots or diffs, never executing them. Start with the changed files and nearby authorized context; ask the person for missing definitions.

- Establish the intended security invariant: which identity may perform which operation on which resource, what must remain private, and which input is untrusted.
- Trace a relevant input from entry point through validation and authorization to its use. Check where trust decisions are made and whether the same rule applies on every relevant branch, including failures and default values.
- Distinguish a missing control from an intentionally enforced control elsewhere. Check the caller, shared middleware, type constraints, and the effective configuration only among supplied inputs. A dangerous-looking line alone is not a finding.
- Compare a positive fixture with a corrected/clean fixture or a known-good code path. For example, a policy function that checks role and resource membership against one that checks both plus explicitly denies unspecified cases. Record the observable difference; do not derive an exploit or payload.
- Propose the smallest safe correction, including failure behavior, error handling and tests. Give exact file/line references, assumptions and impact supported by the evidence. Do not patch source directly from this workbench; provide a reviewable recommendation.
- Mark confirmed only when the scope, invariant, witness and separate negative control are supported; otherwise mark partly/not confirmed and request missing context.

Deliver a prioritized review plus covered, clean and unreviewed paths. Use the assessment skill for records.
