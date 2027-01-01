# Release process

Beam Bench releases are built from version tags by the platform workflows in
`.github/workflows`. Release assets include signed desktop packages, standalone
CLI archives, checksums, and corresponding source.

## Prepare a release

1. Add the release notes to `CHANGELOG.md`.
2. Set the same version in the workspace `Cargo.toml`, `tauri-app/package.json`,
   and `tauri-app/src-tauri/tauri.conf.json`.
3. Refresh both lockfiles, run `npm --prefix tauri-app run licenses:generate`,
   and review any changes to `THIRD_PARTY_LICENSES.md` before committing.
   Run the project quality checks.
4. For controller changes, run `npm --prefix tauri-app run test:machines`
   and review the [virtual controller report](testing/virtual-machines.md),
   including unsupported and untested cases.
   Copy `docs/testing/release-smoke-record.md`, complete the high-risk smoke
   record, and keep it with the release's working files. Do not commit it.
   Record unavailable hardware or platforms as `Not run`; do not silently treat
   them as passed.
5. Build the corresponding-source archives with
   `scripts/build-gpl-source-archives`.
6. Commit and push the exact release source to `main`. Version and dependency
   changes start full CI automatically. If the latest run for this commit
   selected only some checks, run `gh workflow run ci.yml --ref main` while
   the release commit is still at the tip of `main`. Wait for it to finish.
7. From the release checkout, run `python3 scripts/ci.py verify-release`.
   It requires the latest main push or manual CI run for this exact commit to
   be green, including **Full release checks** and each platform job.
   Rerun interrupted checks, including a hosted Mac that never started.
   Fix failures before proceeding. A local run cannot satisfy the remote gate.
8. Create and push the matching `v<version>` tag only after verification.

## Build and publish

All three packaging workflows and local macOS builds (including resume)
repeat the CI check on the checked-out commit before building. Local macOS
builds need Python 3 and an authenticated GitHub CLI with Actions read access.
The local `--check` preflight can still run before the tag exists.

After CI passes and the matching tag is pushed, start both package builds
without waiting for the first one to finish. Use the tag for both the workflow
revision and the source. For example, from the clean tagged checkout:

```sh
tag=$(git describe --tags --exact-match HEAD)
gh workflow run release-windows.yml --ref "$tag" -f tag="$tag" -f attach_to_release=false -f include_msi=false
gh workflow run release-linux.yml --ref "$tag" -f tag="$tag" -f attach_to_release=false
scripts/release-macos-local
```

These commands start independent builds. A successful dispatch only confirms
that GitHub accepted the request. Record each run ID and verify that both
build jobs succeeded for the tagged commit. If a job fails, retry only that
platform for the same commit. Keep the successful artifacts and evidence
separate by platform and run ID. Verify the signatures, checksums, installers,
CLI archives, and source archives before publishing or updating the manifest.

### Linux packaging recovery

If a generated launcher changes after a tag is created, keep the original
source and other signed builds. With owner approval, dispatch
`release-linux.yml` from `main` with the original tag as the `tag` input and
`attach_to_release=false`. This is a packaging-only exception to the matching
workflow ref rule. Both commits must pass full CI. The workflow compares
their trees and allows differences only in the Linux workflow, hardening
script, runtime tests and associated release documentation.

The build and desktop startup tests still use the tagged checkout. The
hardening script and its tests run from a separate checkout pinned to the
workflow commit. Verify both commit IDs in the run log and include the
packaging revision and corresponding scripts with the release. All normal
signature, startup and publication checks still apply. The optional
connected-library account test accepts only builds run from the tag. If
that test is required, use a new tag and the normal release process.

### Package validation

For package validation, use a prerelease version and matching tag. The Linux and
Windows workflows save signed workflow artifacts without attaching them to a
GitHub Release by default. Enable `attach_to_release` only for an authorized
release upload. The local macOS script stages artifacts without uploading them.

Each platform workflow runs the critical planner, machine-service, and frontend
tests against the checked-out tag before packaging. A source-test failure is a
release failure even if an installer can still be built locally.

The macOS workflow retries the Tauri packaging command up to three times. This
covers temporary Apple timestamp or notarization service failures that can
occur after compilation has completed. A run that still fails after all three
attempts must be inspected rather than published.

The Windows workflow treats the signed NSIS setup executable as the required
desktop and updater artifact. The MSI is optional because it is not used by the
website or application updater. Enable `include_msi` only when an MSI is needed.
An MSI failure does not discard a valid signed NSIS build, and the workflow
uploads the generated WiX inputs as a diagnostic artifact when MSI packaging
fails.

Windows release builds pass `.cargo/windows-release.toml` and an explicit
`--target x86_64-pc-windows-msvc` to Cargo. This statically links the C and C++
runtime in both the desktop and CLI, including native geometry dependencies.
Tauri's default runtime handling alone left `MSVCP140.dll` imports in 0.2.34.
Keep the explicit target so the flags do not apply to host proc macros and build
scripts. Desktop bundles are under `target/x86_64-pc-windows-msvc/release/bundle`.

The CLI packager and signed installed-desktop smoke reject ordinary or delayed
imports of separately installed Visual C++ runtime DLLs. Required Windows CI also
builds the actual release executables and starts them with invalid application-local
`MSVCP140.dll`, `VCRUNTIME140.dll` and `VCRUNTIME140_1.dll` files. A dynamically
linked C++ control must first succeed normally and fail with those files present,
proving the runner's preinstalled runtimes cannot mask a regression. The desktop
must reach `Frontend ready` on two launches. This test leaves system DLLs and
executable bytes unchanged. PR binaries are unsigned; releases still require the
signed installer and installed-desktop smoke above. No release is published by CI.

The Linux workflow repairs the generated AppImage before signing it. The repair
removes host-level systemd, Wayland, GLib, and GStreamer libraries that linuxdeploy can
copy from the build runner even though the host graphics and WebKit stack must
provide them. `scripts/harden-linux-appimage --check <artifact>` is the
deterministic release audit and must pass on the final signed binary.
The generated ELF launcher overrides GStreamer's system plugin paths. A
desktop executable wrapper restores the user's original values after that
launcher runs, allowing GStreamer's normal host discovery when unset. Both
wrappers are required; changing only the GTK hook is too early.

The Linux workflow also runs the final AppImage's complete launcher chain
against installed host `appsink`, `v4l2src`, and `videoconvert` plugins and a
three-frame synthetic capture pipeline. To repeat this check on Linux with
SquashFS tools and GStreamer base/good plugins installed:

```sh
BEAMBENCH_TEST_APPIMAGE=/absolute/path/to/Beam.Bench.AppImage \
  python3 scripts/test-linux-appimage-runtime.py
```

This test substitutes a media probe for the extracted desktop binary while
retaining the packaged launchers. It does not validate a physical camera or
change the signed AppImage.

The release also launches the unmodified signed AppImage in disposable Ubuntu
22.04, 24.04 and 26.04 containers. Each host must reach the actual desktop's
`Frontend ready` callback and remain alive. Both X11 and mixed Plasma/Wayland
environment variables are exercised with Xvfb. This is software-rendered X11
coverage, not a native KWin/Wayland or physical hardware test. Docker's nested
WebKit sandbox limitation is handled only inside the isolated test containers.
The package is mounted read-only, with a fresh home, an unprivileged user and
network access disabled. Linux artifacts cannot be attached to the release until
these checks pass. Evidence is uploaded as a workflow artifact.

```sh
python3 scripts/test-linux-appimage-desktop.py /absolute/path/to/Beam.Bench.AppImage \
  --output linux-desktop-smoke.json
```

Keep the oldest-supported Ubuntu 22.04 build runner even when adding newer test
hosts. Read [Linux packaging incidents](testing/linux-packaging-incidents.md)
before changing packaging. In particular, a substituted media probe and a clean
library audit missed the 0.2.31 startup regression. All three checks are required.

The same test covers automatic relaunch environments from older AppImages.
It checks camera capture and font discovery after the previous mount is gone,
including the GStreamer overrides exported before 0.2.31. Keep this transition
coverage when changing either launcher. See
[Linux AppImage relaunch](testing/linux-appimage-relaunch.md) for the scope and
remaining native updater checks.

Use a single publishing step after all packages pass. If uploading directly
from workflows, dispatch those runs one at a time. Runs with
`attach_to_release=true`, the macOS fallback, and connected-library validation
share a per-tag concurrency group. Package-only runs have a separate group for
each platform and tag. Older tags retain their original workflow rules.

Upload immutable versioned assets before replacing the stable update manifest.
Validate the finished manifest with:

```sh
cd tauri-app
npm run update:validate-manifest -- latest.json --check-urls
```

If a release must be corrected after publication, publish a higher-version
hotfix; the updater only moves forward.

A release whose interface fails to load can still receive that hotfix. About
20 seconds after startup the native "could not start" dialog checks for a
newer version and offers to install it. It installs nothing without the
user's choice, uses the same signed manifest and endpoint as the normal
update, and does not check at all when the user has turned off update checks
at startup. This needs the native program itself to start. A package that
fails earlier, such as the 0.2.31 loader error on Linux, cannot update itself
and must still be replaced by hand.

## Laser catalog

The laser catalog brings laser setup news, galvo facts and machine presets to
installed copies between releases. It carries data only: it cannot change
firing power and cannot mark a laser Supported. The app uses a catalog only
when its own catalog key signed it. That key is separate from the app update
key, and its private half is never kept on the server or in this repository.

Check, sign and publish a catalog with:

```sh
cd tauri-app
BEAMBENCH_CATALOG_KEY_PATH=<private key file> \
  npm run catalog:publish -- <catalog.json> --host <ssh host> --remote-dir <folder>
```

The script refuses a catalog the app would read only in part, or whose serial
is not above the live one. It asks before anything goes live, keeps the
previous catalog on the server, and checks what the public address serves
afterwards. The catalog that ships inside the app is
`crates/beambench-service/assets/laser-catalog.json`. Copy each published
catalog into it, so the next release ships what is live.
