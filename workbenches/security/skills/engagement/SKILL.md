---
name: engagement
description: The engagement file, engagement.md, and working within it; read it before making or changing the file or touching any target.
---

The engagement is `engagement.md` in the project folder. You and the person both write it. Make it when there is
none, from what the person tells you, and keep it current as the work goes on.

It has a title line, one line of facts, and four sections, in this shape:

```markdown
# Northwind web and API test

Client: Northwind · Dates: 8 to 19 Dec 2026 · Testing window: Mon to Fri, 09:00 to 18:00 UTC

## How we engage

How the work is done: the approach, test accounts, contacts, the authorisation and anything else the person says
bounds it.

## Targets

- app.northwind.example (web): customer portal, two test accounts
- api.northwind.example (api): behind the portal
- 10.20.0.0/24 (network): staging hosts
- https://github.com/northwind/billing (repository): the billing service's code

## Out of scope

- payments.northwind.example

## Rules

- Allowed: authenticated scanning, test accounts only
- Not allowed: load testing, social engineering
```

Leeway reads the bullets under `## Targets` and `## Out of scope`, so write each as the target first, then its kind
in brackets (web, api, host, network or repository), then a colon and a few words about it. A target is a URL, a
host name (`*.example.com` for every host under it), an IPv4 address or range, or a repository. Leeway stops every
call that names something under `## Out of scope`; the Assessments panel lays out coverage by the targets.

Working within it:

1. Read it before working on any target.
2. Add to `## Targets` what the person asks you to test, and what you find that the engagement covers (a subdomain,
   the address a host resolves to, an API behind a web app), with where it came from.
3. Ask the person when the engagement doesn't say whether something is covered, or a rule is unclear.
4. Never take anything out of `## Out of scope` or move it to `## Targets`; only the person does that. When
   something there looks worth covering, tell them.
5. Take the rules into account, including the testing window, and use your own judgement about timing.
