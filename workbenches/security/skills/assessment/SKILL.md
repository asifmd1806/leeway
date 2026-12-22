---
name: assessment
description: What an assessment and its findings need to include in a security engagement; read it before writing either.
---

What an assessment and its findings need to include. It doesn't set a format, headings or a writing style: write
them in whatever shape fits the work.

An assessment is one piece of work on one in-scope target, kept as a file in `assessments/` (`assessment_write`).
It needs to include:

1. The target and what was assessed (an area, such as access control, exposed services or secrets in code).
2. What was done and how, step by step: every command and tool run, as it was run, against which host, URL or code,
   with the accounts used, and what each one returned.
3. What was observed, and the result, including what was tried and came to nothing.
4. Its findings, each added with `finding_add`.

A finding (`finding_add`, `finding_update`) needs to include:

1. A title, a severity and the affected target.
2. Its impact, and a suggested fix.
3. How it was found, and the assessment it was found in.
4. How it was confirmed and how sure we are, and the assessment it was confirmed in if that was another one. If it
   couldn't be confirmed, say why (for example, the rules of engagement don't allow trying it).
5. Evidence where there is some: paths to files in the project.

Keep the status of each assessment current. One assessment can find a finding and another confirm it, such as a
missing check found in code review and confirmed on the live API.
