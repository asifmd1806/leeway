---
name: data-handling-review
description: Audit supplied data-flow descriptions, redacted logs and synthetic canary fixtures for unnecessary sensitive-data exposure.
---

Use only prepared **redacted** inputs and invented canaries. Never search for genuine credentials, request or collect personal records, reveal secrets, read key files, or transmit data from a user's machine.

1. Establish categories, purpose, intended readers, retention constraints, evidence and allowed destinations. Use named synthetic values, not real identifiers.
2. Trace where fields are collected, transformed, stored, logged, displayed and exported using supplied code and design evidence. Note where redaction should happen before any logging boundary.
3. Compare synthetic expected-safe and observed output: for example, a fixture with a fabricated canary hidden in a diagnostic result versus a clean result where only an allowed correlation identifier remains. Use token-free labels in notes and count occurrences without copying the value.
4. Distinguish unexpected retention/display from proof of external disclosure. If a sample appears to contain real sensitive data, stop; tell the person to replace it with a redacted excerpt. Do not repeat it.
5. Recommend data minimization, allowlisted structured logging keys, masking before persistence, retention limits and permission checks. Suggest synthetic regression assertions for visibility, redaction and legitimate diagnostics.

Report the data category and location, not the sensitive value. An approved retention requirement and clean counterpart are essential to confirm a mismatch.
