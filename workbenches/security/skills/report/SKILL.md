---
name: report
description: What a security report needs to include; read it before writing or changing one.
---

What a report needs to include. It doesn't set a format, headings, sections or a writing style: what a report
covers (the whole engagement, one team's findings, an interim update) and how it is laid out is up to the person.

A report (`report_write`) needs to include, for whatever it covers:

1. The scope and rules it was done under.
2. Everything that was done, in detail: each assessment behind it, and the full list of actions (every command and
   tool call, on which target, when, and what came of it, including what was stopped or failed). Put the list in
   as a live `activity` part, and say in words what the main steps showed.
3. Every finding it covers, with its severity, its impact and a suggested fix.
4. How each finding was found and how it was confirmed, and how sure we are. If a finding couldn't be confirmed,
   say so and why.
5. The evidence and the assessments behind each finding.
6. A summary a non-technical reader can follow.

Facts that live in the engagement, the assessment files or the chats (severity counts, a findings table, one
finding's details, the assessments, the engagement, the list of actions) can go in as live parts, so a fix to a
finding shows in every report that pulls it in; write the rest by hand. Read the finding and assessment files first,
and don't state anything they don't support.

Use inline text, facts, checklists, tables and live parts only; report writes do not accept path- or artifact-backed
attachments. Cite the prepared input line ranges and snapshot fingerprints in the assessment instead.
