---
name: fix-failing-tests
description: Get a failing test suite green by finding each failure's cause, fixing the code (not the test, unless the test is wrong), and proving it with a full run.
---

1. Run `run_tests` to see what fails. If many fail, look for one shared cause (a build error, a missing fixture, a
   changed interface) before working test by test.
2. For each failure: read the test and the code it exercises, reproduce it alone (pass a narrower "command"), and
   find the cause before changing anything.
3. Fix the code. Change a test only when it is wrong about the intended behaviour, and say so when you do. Never
   delete, skip or weaken a test to get a green run.
4. Re-run the single test, then the whole suite with `run_tests`.
5. Report what was failing, the cause, what you changed, and the final counts.
