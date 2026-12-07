# Repository workflow

This project is maintained by its owner. Finish completed work with a clean
checkout on `main`, committed and pushed to `origin/main`.

- Temporary branches and pull requests are useful while work is underway.
  Merge validated work and remove its branches before handing completed work
  back to the owner.
- Respect required checks and repository rules. Do not bypass a failing check
  or merge incomplete changes just to remove a branch. Explain any blocker.
- Review untracked files as well as tracked changes. Preserve unrelated work;
  do not discard it or publish private planning material without authorization.
- Remove obsolete worktrees after preserving any needed files and verifying
  their work is on `main`.
- Merging source changes does not authorize publishing a release. Follow the
  owner's release instructions and `docs/releasing.md` when a release is requested.

## Public repository content

This repository is public. Keep it minimal: commit only what users and
contributors need.

- Do not name other laser software. Name a machine or controller only where
  users need it to identify their own hardware, such as presets and
  compatibility tables.
- Keep working material out of the repository: research notes, investigation
  tools, review reports, raw test logs, probe scripts and dated notes. Use the
  gitignored `docs/superpowers/` folder.
- Never commit third-party firmware, drivers or calibration data.
- Add a `CHANGELOG.md` entry under Unreleased for each user-visible change.
- When unsure whether something belongs in public, ask the owner first.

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
