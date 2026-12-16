## What changes

Before:

After:

## Before opening

- [ ] `scripts/pr-check.sh` passes (front end build and tests, Cargo.lock, and the Rust tests for what this changes)
- [ ] A setting, flag or command added here is described in `docs/configuration.md` or `docs/cli.md`
- [ ] Screenshots are attached if anything on screen changes

The "PR checks" workflow then runs the same steps and adds the macOS and Windows compile, the static Linux
command-line build and the Linux installers when the change can affect them. Merge once "PR checks" is green.
