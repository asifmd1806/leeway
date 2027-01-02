---
name: assessment
description: Record scoped defensive assessments and evidence-backed findings with uncertainty and negative controls.
---

Use `security_review_input` for evidence, and `security_review_record` to create a new Markdown note.
Do not modify original input or overwrite notes. The person can edit existing notes. A retest is a new
assessment linked to the earlier finding. Use new numeric A-01 / F-001 IDs.

Assessment Markdown:

```markdown
---
id: A-01
target: review/policy.rs
assessed: Authorization policy
status: done
---

## Goal
Intended invariant, permitted scope, source version.

## What was reviewed
Actual files/lines, expected behavior, observed evidence, clean control.
Distinguish supplied results from tests run elsewhere. Include unsuccessful checks and gaps.

## Findings
F-001, or no finding in the covered checks.
```

Set the front-matter status to `planned`, `in progress`, or `done`. Done requires evidence in the target and
completion of the stated limited review scope, not that all security properties passed. Use in progress while
required evidence or a control is pending.

Finding Markdown:

```markdown
---
id: F-001
title: Default policy does not deny unspecified roles
severity: medium
target: review/policy.rs
verified: partly
found_in: A-01
---

## What it is
Expected vs observed behavior and context.

## Impact
Supported consequence, assumptions, limits.

## How it was found and confirmed
Witness, clean comparison, uncertainty and alternative explanations.

## Fix and retest
Minimal proposed correction, regression acceptance, owner and evidence needed.
```

Use `critical`, `high`, `medium`, `low`, or `info`; verification is `confirmed`, `partly`,
or `not confirmed`. Supply an evidence array of `{path,start_line,end_line,sha256}` objects separately,
not free-form evidence metadata. Confirmed findings require at least one target witness and a separate
permitted clean/negative control `{path,start_line,end_line,sha256,comparison}`. Use the SHA-256 returned by the input tool; if the file changes, review it again. The tool validates path,
line range and fingerprint, not whether the evidence semantically proves the claim. Explain why controls support the
judgement; when unavailable, downgrade confidence. Do not include raw secrets, payloads or private identifiers.
