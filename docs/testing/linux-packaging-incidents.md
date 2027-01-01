# Linux packaging incidents

Read this record before changing AppImage packaging or publishing a release.
Build on Ubuntu 22.04 to retain the GLIBC_2.35 floor, then start the exact signed
package on old and new distributions. Never infer startup from source tests,
`ldd`, a live launcher process or a substituted media probe alone.

## 0.2.14 to 0.2.15, Kubuntu graphics startup

The 0.2.15 hotfix removed bundled Wayland, GLib and GStreamer libraries after
they conflicted with newer host Mesa/WebKit libraries and caused
`EGL_BAD_PARAMETER`. The original 0.2.14 package contained 29 incompatible
libraries. The repair audit and dependency resolution passed on Ubuntu 22.04
and 26.04, but the release record explicitly marked native Kubuntu launch as
not run. See [PR 48](https://github.com/schmnr/beambench/pull/48).

## 0.2.31 and 0.2.32, failure before native logging

A Kubuntu user reported that 0.2.30 started and the releases after it did not.
The earlier 0.2.15 incident above also involved Kubuntu.

Commit `f51dd19f` added a desktop wrapper to restore GStreamer discovery after
linuxdeploy's ELF launcher modified the environment. The wrapper's
`#!/usr/bin/env bash` invokes the host's `env` with bundled `usr/lib` ahead of
host libraries. Ubuntu 26.04's rust-coreutils `env` requires `LIBSYSTEMD_254`,
but the AppImage's `libsystemd.so.0` exports only through `LIBSYSTEMD_252`.
The loader exits before Rust can create `diagnostics/startup.log`:

```text
/usr/bin/env: .../usr/lib/libsystemd.so.0: version `LIBSYSTEMD_254' not found
```

SHA-verified published 0.2.30, 0.2.31 and 0.2.32 packages were compared on
Ubuntu 22.04, 24.04 and 26.04. All three started on the two older bases. Only
0.2.30 started on 26.04. Removing bundled `libsystemd.so*` restored 0.2.31 and
0.2.32 without changing their desktop executables or glibc floor. A fully
repacked candidate reached `Frontend ready` on all three hosts in both X11 and
mixed Plasma/Wayland environments.

The existing media test substituted a host shell probe for the desktop binary.
That covered camera plugins and fonts, but did not prove that the actual
frontend could start. A clean deterministic audit also checked only libraries
already known to cause trouble. Both gaps allowed the package to pass.

## 0.2.37, launcher executable only by root and its group

The AppImage catalog's [test](https://github.com/AppImage/appimage.github.io/pull/11129#issuecomment-6561393055)
rejected the published package before frontend startup. Its SHA-256 is
`ab54b2e3c540ee5fcd079a23701f803c0d914f5d88d6bcb3ffb081ea7ad05ed6`.
Inspection of the SquashFS metadata confirmed root-owned `AppRun.wrapped`
with mode `0750`, while `AppRun` and the desktop executables were `0755`.
The missing execute permission for other users explains the catalog's
`Permission denied` error.

An unprivileged extraction can give the extracting user ownership and hide
this defect. Final-package checks must audit the stored permission bits even
when an extracted launch reaches `Frontend ready`. Repair all directories and
files with `a+rX`, explicitly make the complete launcher chain executable for
everyone, and do this before signing. The audit must also reject a launcher
with no execute bits when the rest of the runtime policy is already current.

## 0.2.71, GTK launcher format changed before publication

Tauri CLI 2.12.6 emits the former X11 override as a comment. The packaging
audit rejected the changed launcher before distribution. Use the active or
commented override as the insertion point for the display, font and relaunch
policy. Reject ambiguous hooks and require exactly one policy invocation.
Test both input formats and the final signed desktop on all three Ubuntu hosts.

## Required prevention and troubleshooting

- Audit and repair before signing. Reject bundled `libsystemd.so*` as well as
  the other host ABI libraries in `scripts/harden-linux-appimage`.
- Start the final signed package with `scripts/test-linux-appimage-desktop.py`.
  Keep all three host versions and both environments in the release workflow.
  Require frontend readiness and reject exits or timeouts. Retain camera,
  font, synthetic-frame and inherited update-relaunch tests separately.
- For a new startup report, compare the last working and first failing
  published packages on the same host. Check packaging changes before asking
  the user to reinstall runtime packages or edit environment variables.
- Capture terminal stderr even when `startup.log` is absent. Loader failures
  can occur before native logging starts. Keep the exact symbol error and
  inspect which bundled library overrides the host library.
- Record test limits. Containers use Xvfb, software rendering, fresh homes,
  no network and no physical laser or camera. Mixed Wayland variables exercise
  fallback policy, not native KWin/Wayland. Native checks remain separate.
- Correct published packages with a higher-version hotfix. Preserve immutable
  previous release files and advance stable only after final-artifact checks.
