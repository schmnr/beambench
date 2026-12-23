# Third-Party Notices

## GLib Rust bindings security backport

The Linux desktop uses the MIT-licensed `glib` 0.18.5 Rust bindings through
Tauri's GTK3 stack. Beam Bench vendors that compatible version with upstream's
fix for RUSTSEC-2024-0429, passing a mutable output pointer in
`VariantStrIter::impl_get`. See `vendor/glib/LICENSE`,
`vendor/glib/README.beambench.md`, and `docs/dependency-security.md` for the
original source, fix and optimized regression evidence.

## Potrace bitmap tracing

Beam Bench contains a Rust port and modification of Potrace 1.16:

- Project: <https://potrace.sourceforge.net/>
- Copyright: Copyright (C) 2001-2019 Peter Selinger
- License: GNU General Public License version 2 or, at your option, any later
  version (`GPL-2.0-or-later`)

The ported files are in `crates/beambench-core/src/potrace`. They were
translated to Rust and adapted to Beam Bench's bitmap, geometry, path, and
numeric representations on 2026-04-16. Each ported file carries the original
copyright, license identifier, and dated modification notice. The complete GPL
version 2 text is in `LICENSES/GPL-2.0.txt`.

"Potrace" is a trademark of Peter Selinger. Beam Bench is not endorsed by or
affiliated with the Potrace project.

## MeerK40t controller interoperability reference

Beam Bench's independently implemented Ruida, Lihuiyu and JCZ LMC galvo
protocol support was developed with reference to the corresponding modules in
MeerK40t:

- Project: <https://github.com/meerk40t/meerk40t>
- Reference commit: `76106c5bc54e4a33c9248e9916a0e3009b5bbf5d`
- Copyright: Copyright (c) 2021 meerk40t
- License: MIT

The Lihuiyu work also uses the `LHYMicro-GL2` specification published by
Lihuiyu Studio Labs and archived with that pinned MeerK40t revision as the
authoritative wire-level reference. Beam Bench does not include vendor
binaries, firmware, or USB driver DLLs.

The JCZ LMC galvo work was written fresh in Rust from reading that revision's
galvo module (`meerk40t/balormk`). Its tests compare Beam Bench's output with
transcripts recorded by running that module's controller, unmodified, against
a recording connection; the transcripts and the script that produced them are
in `crates/beambench-galvo/tests/jcz_golden/`. Beam Bench does not include or
load controller board firmware, including the firmware that some JCZ
compatible boards need loaded by the host, and does not include any lens
correction file.

> Permission is hereby granted, free of charge, to any person obtaining a copy
> of this software and associated documentation files (the "Software"), to deal
> in the Software without restriction, including without limitation the rights
> to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
> copies of the Software, and to permit persons to whom the Software is
> furnished to do so, subject to the following conditions:
>
> The above copyright notice and this permission notice shall be included in all
> copies or substantial portions of the Software.
>
> THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
> IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
> FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
> AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
> LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
> OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
> SOFTWARE.

## PiLight MIT interoperability and module references

Selected interoperability modules in Beam Bench adapt or reference code from
PiLight under its MIT license option:

- Project: <https://github.com/stevemakeseverything/PiLight>
- Reference commit: `1aed62f` (`v0.32.1`)
- Copyright: Copyright (c) 2026 PiLight Developers
- License: MIT (`MIT OR Apache-2.0`; Beam Bench uses the MIT option)

The Ruida byte swizzle and bed travel register references in
`crates/beambench-ruida/src/protocol.rs` and `settings.rs` draw on
`crates/core/src/ruida.rs`. The optional xTool S1 startup sequence
uses the command reference in `crates/core/src/plugin.rs`.

This covers the HTTP/MJPEG network camera frame fetcher in
`crates/beambench-camera/src/network_source.rs` (adapted from
`src-tauri/src/net_camera.rs`), the Ruida USB FTDI (VCP) serial framing
reference in `crates/beambench-ruida/src/transport.rs` (referencing
`src-tauri/src/session/ruida.rs`), the `.lbdev`/`.lbzip`/`.lbvendor` field
mapping reference in `crates/beambench-core/src/import_lbdev.rs` (referencing
`src/lib/lbdev.ts` and `src/lib/lbvendor.ts`), the EZCad2 `markcfg` INI key
mapping reference in `crates/beambench-core/src/import_galvo_cfg.rs`
(referencing `crates/core/src/jcz.rs`), the JCZ UV source reference in
`crates/beambench-galvo/src/jcz/protocol.rs` and `jcz/list.rs` (referencing
`crates/core/src/jcz.rs`), the galvo rotary strip-splitting and BSL/JCZ rotary
motor modules in `crates/beambench-galvo/src/rotary.rs`, `bsl/rotary.rs`, and
`jcz/rotary.rs` (adapted from `crates/core/src/galvo_rotary.rs`, `bsl.rs`, and
`jcz.rs`), the generic BSL downward Z-axis stepping and depth-stretch planner
in `crates/beambench-galvo/src/bsl/z_axis.rs` (adapted from
`crates/core/src/galvo_z.rs` and `crates/core/src/bsl.rs`), the DIY galvo field calibration solver in
`crates/beambench-galvo/src/field_cal.rs` (adapted from
`crates/core/src/galvo_cal.rs`), the xTool V2 TLS WebSocket transport, camera calibration warp helpers, and
job compilers in `crates/beambench-xtool/src/v2/` and
`crates/beambench-xtool/src/v2_*.rs` (adapted from `crates/xtool/src/v2.rs`,
`crates/core/src/xcam.rs`, `crates/core/src/xtool_gs.rs`, `xtool_p3.rs`,
`xtool_v2.rs`, and `src-tauri/src/session/xtool_v2/`), along with the
standalone xTool V2 golden parity fixtures in
`crates/beambench-xtool/tests/v2_golden/` generated offline from unmodified
`crates/xtool/src/v2.rs` and `crates/core/src/{xtool_gs,xtool_p3,xtool_v2}.rs`
at commit `1aed62f`, and the opt-in protocol capture redactor
and loopback proxy reference in `crates/beambench-common/src/capture_redact.rs`
and `crates/beambench-service/src/ops/protocol_capture.rs` (adapted from
`crates/laserlink/src/redact.rs` and `recorder.rs`), the Aliencell Wi-Fi
ZMTP 3.1 + HTTP client, `.al` ZIP job packager, and dual-camera bed stitcher in
`crates/beambench-aliencell/` (adapted from `crates/core/src/aliencell.rs`,
`src-tauri/src/aliencell.rs`, and `session/aliencell.rs`), together with the
deterministic golden parity fixtures generated from those unmodified modules in
`crates/beambench-aliencell/tests/aliencell_golden/` and Aliencell
USB preset parameters referenced from `devices/com.aliencell.*/device.json`, and
the Beta offline TopWisdom `.out` and Trocen `.ud5` encoders in
`crates/beambench-service/src/ops/offline_exporters.rs` (adapted from
`crates/core/src/topwisdom_job.rs`, `trocen_job.rs`, and `ruida_job.rs`), whose
standalone golden parity fixtures in
`crates/beambench-service/tests/topwisdom_golden/` and
`crates/beambench-service/tests/trocen_golden/` were generated offline from the
unmodified `pilight_core::topwisdom_job::out` and `pilight_core::trocen_job::ud5`
encoders at commit `1aed62f` without copying any vendor binaries. The MIT permission and warranty
text reproduced above applies to these adapted modules. Beam Bench does not
include any third-party vendor binaries, firmware, material libraries, or lens
calibration data.

## nusb native USB access

Beam Bench uses `nusb` 0.2.5 for native-platform access to the CH341 USB
interface used by the Experimental Lihuiyu adapter:

- Project: <https://github.com/kevinmehall/nusb>
- Author: Kevin Mehall
- License: Apache-2.0 OR MIT (Beam Bench uses the MIT option)

The MIT permission and warranty text reproduced above applies to this
dependency. Beam Bench does not bundle libusb or a proprietary CH341 driver.

## pdf417 encoder

Beam Bench vendors the `pdf417` 0.2.1 encoder:

- Project: <https://github.com/Sofiman/pdf417>
- Copyright: Copyright (c) 2023 Sofiane
- License: MIT

The MIT permission and warranty text reproduced above applies to this
dependency. Its original license is also retained at `vendor/pdf417/LICENSE`.

## Liberation Sans

Beam Bench bundles `LiberationSans-Regular.ttf` as a fallback font:

- Digitized data copyright (c) 2010 Google Corporation
- Copyright (c) 2012 Red Hat, Inc.
- License: SIL Open Font License, Version 1.1

The complete license is in `LICENSES/OFL-1.1.txt`. Liberation is a trademark
of Red Hat, Inc. registered in the United States and other jurisdictions.

## Geist and Geist Mono

Beam Bench bundles the Geist and Geist Mono variable typefaces (via the
`@fontsource-variable/geist` and `@fontsource-variable/geist-mono` packages) as
its interface fonts:

- Copyright 2024 The Geist Project Authors (<https://github.com/vercel/geist-font>)
- License: SIL Open Font License, Version 1.1

The complete license is in `LICENSES/OFL-1.1.txt`.

## Package dependencies

Beam Bench also links or bundles the Rust and JavaScript packages recorded in
`Cargo.lock` and `tauri-app/package-lock.json`. Their copyright and license
notices remain the property of their respective authors. Release builds must
include the dependency notices generated by `scripts/generate-license-report.mjs`
alongside this file.
