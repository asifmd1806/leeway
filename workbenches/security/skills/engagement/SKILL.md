---
name: engagement
description: Work within a security engagement's targets, scope and rules of engagement; read them before touching any target.
---

What working within an engagement needs to include. It doesn't set how you write anything.

1. Read the engagement (`engagement_get`) before working on any target: the targets, the scope, the rules of
   engagement, the testing window and the contacts.
2. Stay inside scope. Check anything you're unsure of with `scope_check`. A target can be a web app or API, a host,
   an address range or a repository.
3. Add targets yourself with `target_add`: what the person asks you to test, and what you find that the scope
   covers. Note where each came from.
4. Take the rules of engagement into account, including the testing window, and use your own judgement about timing.
   Leeway doesn't block a call because of the time.
5. Ask the person when the scope doesn't say whether something is covered or a rule is unclear, rather than
   guessing.
6. When something outside the scope, or listed as out of scope, looks worth covering, draft a scope change request
   with `scope_change_draft` for the person to send. Don't touch it until they've brought it into scope.
