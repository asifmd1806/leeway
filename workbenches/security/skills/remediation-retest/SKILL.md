---
name: remediation-retest
description: Turn evidence-backed findings into owner-reviewable corrections and validate supplied remediation/regression evidence.
---

Load the original assessment and finding context supplied for review. Do not equate a proposed patch, a code diff or an unrun test with a resolved finding.

1. Restate the invariant and baseline failure; cite the exact prepared evidence. Identify dependencies and unintended functional consequences.
2. Recommend the minimal correction, owner, acceptance criterion and rollback plan. Prioritize systemic fixes over one-off symptoms. Changes are proposed for the owner’s normal development process, not executed here.
3. Request prepared corrected source/fixture test results for the **same** scenario and environment; record the distinct original and corrected source revisions. Compare original failure and corrected result with an independent clean control/legitimate success case. Ensure both required denial and legitimate functionality hold.
4. Record regression scope, source version, test status, expected and observed outcomes and gaps. If checks were not run, say not run; if only static text changed, say static improvement, not verified fix.
5. Create a new assessment for each retest; link the prior finding ID in the note. Do not overwrite past evidence or silently close a finding. Ask the person to update the original finding once the documented retest supports it.

Conclude fixed/partially fixed/unverified/not fixed, with evidence and remaining risk. Stop on missing, ambiguous or contradictory inputs.
