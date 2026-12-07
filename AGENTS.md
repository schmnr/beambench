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

This repository is public. Everything committed here, and every pull request,
issue and commit message, is read by people outside the project.

- Do not name other laser applications or laser makers in code, documents,
  commit messages, pull requests or issues. Name a controller board family
  only where a user needs it to identify their own hardware.
- Keep research into a vendor's device or software private. Tools and
  instructions for recording, comparing or analysing a vendor's traffic,
  notes on an owner's own machine, and vendor correspondence belong in the
  gitignored `docs/superpowers/` folder, not in the app, the CLI or `docs/`.
- Never commit vendor files, firmware, drivers or calibration data.
- Do not commit review reports, raw test logs, probe scripts or dated working
  notes. Summarize results in the existing validation documents.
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
