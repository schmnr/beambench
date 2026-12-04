# Beam Bench 0.2.47 release validation

- Version and tag are 0.2.47 and `v0.2.47`.
- The immutable tag identifies the release source.
- Source preparation began December 4, 2026.
- Physical machines, galvo boards and cameras were unavailable at source
  preparation.

| Area | Result at source preparation | Evidence and final checks |
| --- | --- | --- |
| Machine stop paths | Pass | Regression tests cover Quit from the macOS menu stopping the machine, Stop staying reachable while a remote host runs a job, stop controls recovering after an internal failure, a remote host stopping when its terminal closes, and honest reporting when a stop cannot be confirmed. Emulated controllers only. |
| Settings and project files | Pass | Tests cover keeping profiles when one value is unreadable, Restore Kept Settings, refusing damaged projects, concurrent settings saves, a read-only settings folder, warnings when settings cannot be saved, and refusing to save over a file changed in another window. |
| Groups, export and print | Pass | Tests cover group edits reaching the artwork inside, rotated and scaled selections, and Export Selection and Print Selection including grouped artwork. |
| Connections | Pass | Tests cover macros sent one acknowledged line at a time, the Windows error 31 explanation, and Manual connection opening one port at one speed with no detection. No real Windows adapter was used. |
| JCZ galvo (Experimental) | Pass | Tests run against a virtual board only. The driver has never been run on a physical machine. First-use checks are kept per board across updates. |
| Remote host and local API | Pass | Tests cover the required token, the forwarded tunnel port, confined recovery cleanup, asset import limits and the removed duplicate frame route. |
| Messages and localization | Pass | Tests cover coded messages, which messages offer Report, and all 23 locale catalogs. New translations have had no native-speaker review. |
| Toolchain | Pass | Rust 1.100.1 is pinned. CI's Linux and Windows jobs ran on it with clippy warnings failing the build. |
| Exact release source | Not run | Require passing CI and critical suites on the release source. |
| macOS | Not run | First release built with the pinned toolchain and the added target step. Verify the signed, notarized Universal2 package, CLI, updater archive and isolated launches on Apple Silicon and under Rosetta. |
| Windows | Not run | Verify the final signed NSIS installer, updater signature, runtime imports and two installed launches reaching Frontend ready. |
| Linux | Not run | Start the unmodified signed AppImage on Ubuntu 22.04, 24.04 and 26.04. Keep the launcher and library audit, camera, font and inherited update-relaunch checks. Native Plasma/Wayland and physical hardware remain unavailable. |
| Update offer after a failed start | Not run | Tested with stand-ins only. Exercise it on a packaged build before advancing stable. |
| Updates and source | Not run | Verify signatures, checksums, corresponding source and hosted URLs before advancing the stable updater. Exercise an isolated update from 0.2.46. |

Publish after the final artifact checks pass. Retain artifact hashes and the
evidence from the platform and updater checks with the release.
