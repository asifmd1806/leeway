---
name: engagement
description: Work within a security engagement's targets, scope and rules of engagement; read them before touching any target.
---

What working within an engagement needs to include. It doesn't set how you write anything.

1. Read the engagement (`engagement_get`) before working on any target: the targets, the scope, the rules of
   engagement, the testing window and the contacts.
2. Stay inside scope. Check anything you're unsure of with `scope_check`. A target can be a web app or API, a host,
   an address range or a repository.
3. Take the rules of engagement into account, including the testing window, and use your own judgement about timing.
   Leeway doesn't block a call because of the time.
4. Ask the person when a target or a rule is unclear, rather than guessing.
5. When something outside the scope looks worth covering, draft a scope change request with `scope_change_draft`
   for the person to send. Don't touch it until they've added it as an in-scope target.
