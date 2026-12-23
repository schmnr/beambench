# Repository workflow

This project is maintained by its owner. Finish completed work with a clean
checkout on `main`, committed and pushed to `origin/main`.

- The owner is the sole developer. Run the local checks for what you changed
  (Rust tests, clippy and format; front-end type-check, lint, tests and build),
  then land tested work on `main` without waiting for GitHub's checks: push a
  fast-forward, or open a pull request and squash-merge it. Keep history
  linear. Never force-push `main`.
- GitHub's checks run on `main` after each push, and a newer push cancels
  the run for an older one. Only the session whose push is newest on `main`
  looks at the result; a session whose push was followed by another's has
  nothing to wait for. A red run on `main` blocks the next release. Fix it
  soon, because a second failure can hide behind the first, but other work
  may go on meanwhile.
- All checks must be green on the release commit before a release is
  published. See `docs/releasing.md`.
- Temporary branches are useful while work is underway. Remove them before
  handing completed work back to the owner. Do not land incomplete changes
  just to remove a branch. Explain any blocker.
- Review untracked files as well as tracked changes. Preserve unrelated work;
  do not discard it or publish private planning material without authorization.
- Remove obsolete worktrees after preserving any needed files and verifying
  their work is on `main`.
- Merging source changes does not authorize publishing a release. Follow the
  owner's release instructions and `docs/releasing.md` when a release is requested.

## Public repository content

This repository is public. Keep it minimal: commit only what users and
contributors need.

- Do not name competing general-purpose laser software (multi-brand apps meant
  to drive many lasers). Naming a machine, controller, or its bundled
  manufacturer/controller software is fine where users need it to identify
  hardware or import factory settings.
- Keep working material out of the repository: research notes, investigation
  tools, review reports, raw test logs, probe scripts and dated notes. Use the
  gitignored `docs/superpowers/` folder.
- Never commit third-party firmware, drivers or calibration data.
- Add a `CHANGELOG.md` entry under Unreleased for each user-visible change.
- When unsure whether something belongs in public, ask the owner first.

## Controller verification

For planner, machine profile, controller or job-output changes, use
`npm --prefix tauri-app run test:machines` from the checkout. Inspect
`target/virtual-machines/report.json` and `paths.html` for regressions.
See [internal simulator checks](docs/testing/virtual-machines.md) for
interactive debugging. Keep generated reports out of git and distinguish
simulation results from physical hardware tests.

## Linux packaging regressions

- Read `docs/testing/linux-packaging-incidents.md` before changing Linux
  packaging or publishing a release. Kubuntu startup has broken repeatedly when
  build-host libraries were bundled alongside newer host libraries.
- Keep the Ubuntu 22.04 builder and validate the final signed, unmodified
  AppImage on Ubuntu 22.04, 24.04 and 26.04. Require the actual desktop's
  `Frontend ready` callback. A library audit, dependency resolution or substituted
  media probe alone does not prove that the app starts.
- Retain camera, font and update-relaunch tests when fixing startup. Report
  unavailable native Plasma/Wayland and physical hardware checks honestly.
