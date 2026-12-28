# Pull request verification

The separate **Pull request verification** GitHub Actions workflow is the pre-merge test gate. It uses a
standard GitHub-hosted Ubuntu runner (standard runners are [free for public repositories](https://docs.github.com/en/actions/concepts/billing-and-usage)),
read-only repository access, no configured secrets, and a 45-minute timeout. Superseded runs for the same PR
are cancelled. It never signs, uploads, publishes, changes repository settings, or starts the desktop release
pipeline.

## Automatic pull requests

Opening, updating, reopening or marking a PR ready for review against main starts verification, including
drafts. The workflow deliberately checks out the **exact PR head SHA**, verifies it, and records the event's base
SHA and merge-base in the job summary. It runs the existing <code>scripts/pr_scope.py --base</code> against the merge-base
rather than reinventing dependency routing. Reviewers must still check that the PR can merge with the current
base; this test is evidence about the exact head, not an untested synthetic merge commit.

- Scope that changes the frontend runs the Node 22 UI unit suite and the production build (<code>npm ci</code>,
  <code>npm test</code>, <code>npm run build</code>), using the committed lockfile. For Rust changes, build the UI before Rust
  compiles it into the desktop/web app, as the release does.
- Scope that changes Rust runs <code>cargo metadata --locked</code> and <code>cargo test --locked</code> on the affected default
  workspace packages, including dependents according to the existing scope script. If the desktop app is
  affected it also runs <code>cargo test --locked -p leeway-desktop</code>. Full scope runs the ordinary default
  workspace tests, UI suite/build and desktop tests.
- A docs-only scope does not pretend to have run Rust/UI tests. The job summary records what was selected.
  The cheap existing updater-configuration check runs in all cases.

This check does not claim native macOS/Windows tests, packaging, cross-compilation, standalone non-default
workspace suites, lint, or manual browser verification. Use <code>scripts/pr-check.sh</code> and targeted/platform
checks for those. A failed, cancelled or timed-out run is not green. We reduce debug-symbol/incremental disk
usage, not assertions; no new artifact/cache storage is enabled.

## Verify an existing draft head without a local rebuild

After this workflow is merged, its **Run workflow** menu can run against an exact commit even if an old draft
branch predates the workflow. Select the **main** branch here (the actual code checkout will be the separately
provided immutable SHA). Do not use the **Desktop app build and release** workflow for this: the latter runs
the release/build machinery and a dispatch on main publishes a release.

Supply:

- <code>head_sha</code>: the full 40-character lowercase SHA from the draft's current head, not a branch name.
- <code>suite</code>: <code>full</code> for UI/default Rust/desktop tests, <code>ui</code> for UI tests/build only, or
  <code>rust-packages</code> to run specific workspace packages.
- With <code>rust-packages</code>, <code>packages</code> is a one-line space-separated list of exact workspace package names.
  Leave <code>targets</code> blank for all their tests, or provide <code>lib</code> and/or exact integration test names,
  space-separated. The workflow validates names against Cargo metadata and passes arguments as arrays.

Example selections:

| What needs verification | Packages | Targets |
| --- | --- | --- |
| Core and workbench unit tests | <code>leeway-core leeway-workbench</code> | <code>lib</code> |
| Project config regression | <code>leeway-app</code> | <code>project_config_resolution</code> |
| Scheduler unit and backend integration | <code>leeway-app</code> | <code>lib schedules</code> |
| Bot fixtures | <code>leeway-app</code> | <code>bots carry_on</code> |

The manual run's workflow ref is main, **not** the tested draft SHA. Do not treat its generic green check on
the dispatch ref as the PR's automatic head check. Compare the SHA printed in the job summary with the current
PR head, and inspect the selected scope, exact test result and any limits; a new head needs new evidence.
For automatic PR verification, use the actual PR run from the next normal opened/synchronized/reopened/
ready-for-review event. No repository protection or automatic merge rule is configured merely by adding this
workflow.

The production release pipeline remains unchanged. The repository owner controls when an infrastructure
change is merged, as with any other PR.
