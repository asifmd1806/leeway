---
name: review-changes
description: Review the uncommitted changes (or a branch) in the working folder for bugs, missing tests and loose ends, and report them by how much they matter.
---

1. See what changed: `git status` and `git diff HEAD` (for a branch, `git diff <base>...HEAD`, with the base the
   person names or the default branch). Read the whole of each changed function, not only the changed lines.
2. Look for, in this order:
   - behaviour that is wrong: off-by-one, unhandled errors, a changed signature with callers left behind, races,
     resources never closed, input trusted that shouldn't be;
   - tests: behaviour changed without a test, or a test that no longer tests what its name says;
   - loose ends: debug output, commented-out code, TODOs added, secrets or local paths committed.
3. Run the tests with `run_tests` if the change touches code they cover.
4. Report most serious first, each as file and line, what goes wrong, and a suggested fix. Say plainly when you
   found nothing serious. Don't change files unless the person asks you to.
