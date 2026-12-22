---
name: assessment
description: The assessment and finding files and what they need to include; read it before writing either.
---

An assessment is one piece of work on one target. A finding is one issue; it is a file of its own because one
assessment can find it and another confirm it. Write both with your file tools, in the project folder:

```text
assessments/a-01-api-access-control.md
assessments/findings/f-001-invoice-skips-ownership-check.md
```

Number them after the highest in use (A-01, A-02 …; F-001, F-002 …) and name the file after the id and a few words
of what it is. Each file opens with `key: value` lines between `---` lines, which the panels and reports read; the
sections below them are free text. Keep `status` current, and edit a file rather than starting another for the same
work.

An assessment:

```markdown
---
id: A-01
target: api.northwind.example
assessed: access control
status: in progress
---

## Goal

## What was done

Step by step: every command and tool run, exactly as run, against which host, URL or code, with the account used,
and what each one returned. Include what was tried and came to nothing.

## What we saw

## Findings

F-001, F-002
```

`status` is planned, in progress or done.

A finding:

```markdown
---
id: F-001
title: Invoice download skips the ownership check
severity: high
target: api.northwind.example
verified: confirmed
found_in: A-01
confirmed_in: A-02
cvss: 8.1
cve:
evidence: evidence/f-001-request.txt, evidence/f-001-response.txt
---

## What it is

## Impact

## How it was found

## How it was confirmed

How sure we are. If it couldn't be confirmed, say why (for example, the rules don't allow trying it).

## Evidence

## Fix
```

`severity` is critical, high, medium, low or info; `verified` is confirmed, partly or not confirmed. `found_in` is
the assessment that found it, `confirmed_in` another that confirmed it, if any. `cvss`, `cve` and `evidence` (paths
in the project, comma-separated) can be left out. A target is one of the engagement's, never one it lists as out of
scope.
