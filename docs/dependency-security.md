# Dependency security

## Development tooling after 0.2.68

The test environment uses a scoped override for jsdom 25 to load parse5
8.1.1 or newer in the 8.x series for
[GHSA-wp8c-jm64-5g84](https://github.com/advisories/GHSA-wp8c-jm64-5g84).
This requires the Node.js 22.12 minimum documented in the README. Remove
the override when upgrading to a jsdom version that uses the fixed parser.
Check pointer events in the Move panel and computed styles when upgrading.

The lockfile also updates the development tools to semver 6.3.2 and 7.8.6
for [GHSA-rfgr-cjwv-66j6](https://github.com/advisories/GHSA-rfgr-cjwv-66j6).

## 0.2.47

Four open advisories are cleared. Three are in development tooling only and
none reaches the packaged application.

- minimatch, used by ESLint and TypeScript ESLint, moves from 11.0.1 to
  11.0.10 for [GHSA-cf2h-pxjq-68xw](https://github.com/advisories/GHSA-cf2h-pxjq-68xw)
  and [GHSA-c859-jr93-m5j4](https://github.com/advisories/GHSA-c859-jr93-m5j4).
  The npm override is now the range `^11.0.8` instead of an exact version. The
  exact pin from 0.2.38 had itself become the affected version and kept
  `npm audit fix` from moving past it.
- cross-spawn, used by ESLint, moves from 7.0.6 to 7.1.2 for
  [GHSA-ghv9-86vm-4v8m](https://github.com/advisories/GHSA-ghv9-86vm-4v8m).
- ws, used by the jsdom test environment, moves from 8.21.0 to 8.23.1.
- The Rust `cookie` crate, a dependency of Tauri, moves from 0.18.1 to 0.18.3
  for [GHSA-8wcq-xq25-7fhm](https://github.com/advisories/GHSA-8wcq-xq25-7fhm).
  Beam Bench does not call the crate itself. The update keeps the lockfile
  clear.

Both `npm audit` and `npm audit --omit=dev` report zero findings on this
lockfile. Full lint and the frontend suite verify the tooling updates.

## 0.2.38

The release audit found [GHSA-g3hv-75wg-m249](https://github.com/advisories/GHSA-g3hv-75wg-m249)
in minimatch, used by ESLint and TypeScript ESLint. An npm override selects
patched upstream 11.0.1 for this development-only dependency. The existing
consumers use its named API, retained by version 11; full lint and frontend
checks verify integration. No machine controller or application runtime API
changes. Keep full and production npm audits clear before publishing.

## 0.2.37

The project, feedback-export and xTool archive dependency is updated from ZIP
2.4.2 to 9.1.3, above the fixed version for
[GHSA-m665-v7pm-7grj](https://github.com/zip-rs/zip2/security/advisories/GHSA-m665-v7pm-7grj).
Project loading explicitly validates local and central file headers before
reading entries. Updating the dependency alone does not enable this opt-in
validation. Imported project assets remain in memory and archive-supplied paths
are not extracted to disk.

The regression changes a local filename while leaving its central-directory
name intact. Without the explicit validation, the project is accepted and the
test fails. With validation, it is rejected. A fixture created by the signed
0.2.36 CLI verifies compatibility with the previous ZIP 2 writer.

The updater's optional legacy archive feature is disabled, removing its separate
ZIP 4.6.1 dependency. The shipped update formats remain raw Windows NSIS EXE,
Linux AppImage and macOS tar.gz. The updater's macOS tar support does not depend
on that optional feature. Keep the existing HTTPS endpoint and signing key, and
verify the production updater engine and final signed packages before publishing.

The resolved workspace lockfile contains only ZIP 9.1.3. Check all target graphs
when auditing this dependency; a host-only macOS tree would miss the updater's
former Windows-only ZIP dependency.

## 0.2.35

Rustls is updated from 0.23.45 to 0.23.46, resolving the four October 2026
Dependabot findings in the previous lockfile. The dependency update originally
proposed in PR #111 is included in this release preparation.

The Linux desktop still uses Tauri's GTK3 stack and its GLib 0.18 API.
GLib 0.20 is not a compatible replacement for that stack. The root Cargo
manifest therefore patches `glib` to [the vendored 0.18.5 source](../vendor/glib/README.beambench.md)
with upstream's two-line fix for
[RUSTSEC-2024-0429](https://rustsec.org/advisories/RUSTSEC-2024-0429.html).
Its version and MIT license are preserved. This does not update or bundle a
different system GLib library, or change the Ubuntu 22.04 build baseline.

An optimized probe calls the affected safe iterator APIs with forward, reverse,
mixed, `nth`, `nth_back`, `last`, `count`, and UTF-8 cases:

```sh
cargo run --locked --release --manifest-path scripts/glib-variant-probe/Cargo.toml
```

On macOS with GLib 2.84.3, the same probe compiled against the unchanged
crates.io 0.18.5 package exited with SIGSEGV, status 139. The backported source
returns `variant_str_iter=ok`. Linux CI runs the optimized probe separately
from the app tests. Release AppImages must still pass the final-package checks
on Ubuntu 22.04, 24.04 and 26.04.

Keep dependency alerts enabled. Do not suppress a finding merely to make the
repository look clean. A scanner that reports the upstream version against
this locally patched source needs the backport and regression evidence attached
to its review. Remove the patch when the GTK/Tauri stack can use a fixed upstream
release directly.

## Frontend tooling

The 0.2.35 lockfile updates the build tooling's Zod dependency to 4.6.7,
addressing [GHSA-mrhx-c7xc-m3w5](https://github.com/advisories/GHSA-mrhx-c7xc-m3w5).
Both the full npm audit and the production-only audit must report zero known
vulnerabilities before publication. The earlier Vitest 5 migration and the
`postcss-selector-parser` 7.1.6 override remain in place. Historical audit
results are retained in Git history; recheck the current lockfile rather than
treating those earlier counts as current.

```sh
cd tauri-app
npm audit
npm audit --omit=dev
```
