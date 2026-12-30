# xTool V2 reference fixtures

These files pin Beam Bench's xTool V2 transport framing, job compilers, and
session exchanges against the MIT-licensed PiLight reference at commit
`1aed62f8f55d35d440b793a7b6bc4a7a41de14e7`
(<https://github.com/stevemakeseverything/PiLight>, Copyright (c) 2026 PiLight
Developers, dual-licensed `MIT OR Apache-2.0`; Beam Bench uses the MIT option).

## Fixtures

1. `frame_envelope_crc.txt` — CRC-16/ARC check vectors and `0xBA 0xBE` binary
   frames for JSON requests/ACKs (`0x04`), file-stream beats (`0x21`/`0xA1`),
   and file-stream pull/data chunks (`0xA1`, zero body CRC).
2. `bgcode_codec.txt` — canonical G-code lines (odd/even integer and fractional
   digit runs, negative floats, `#` comments, multiline P3/F2 Ultra commands)
   packed with `encode_bgcode` and unpacked with `decode_bgcode`.
3. `xf_f2u_dual_source.txt` — 2-layer F2 Ultra `.xf` tar archive (Layer 1 MOPA
   `G22`/`G0H200`/`G0Q65` with `repeat = 3`, Layer 2 Diode `G21`) on `220 x 220`:
   tar member order, `motion.bgcode` length & SHA-256, `description.json`,
   plain motion G-code, and `border.gcode`.
4. `xf_f2u_uv_gs009.txt` — F2 Ultra UV (`GS009-4`, `200 x 200`, `G22`/`G0Q40`,
   no `G0H`, `"light":"uv"`) `.xf` archive and UV frame trace (`S117`,
   `F1440000`). The UV test retains the recorded motion and checks that
   the generated archive leaves the powered border empty.
5. `xf_f2u_center_start_guard.txt` — regression fixture for the UV center-start
   stray-line guard: a path starting at the galvo field center `(100, 100)` must
   still emit an initial `G0X100Y100` jump from `(0, 0)` before the first `G1`
   cut.
6. `p3_vector_and_bitmap.txt` — P3 (`915 x 458`, `thickness = 5.95 mm` →
   `V = 173.9`, `50%` air assist → `M15 S500`) with a vector rectangle and a
   bidirectional horizontal fill block (`# P100 BITMAP HEAD`, modal `G1`,
   `raster_overscan(300) = 8.798 mm`), plus `p3_frame_gcode` hex/SHA-256.
7. `p2s_head_focus_vector.txt` — P2/P2S (`600 x 305`, `# P2s` markers, head Z
   focus `G0Z22`, no bed lift `V`, `6.4%` air assist → `M15 S64`) `.bgcode`
   output and SHA-256.
8. `x1_processing_zip.txt` — X1 CO2 (`615 x 320`, `bed_focus_v = 151.157`,
   `thickness = 3.0` → `V = 148.157`) `PROCESSING.zip` containing vector
   (`M1002 P1`), horizontal bidirectional fill (`M1002 P2`), and horizontal
   bidirectional image (`M1002 P3`, `x1_raster_overscan`, right-to-left
   backlash `0.32 mm`), ZIP member order & IEEE CRC-32s, `task_multi.json`,
   `motor_0.gc`, and red-dot `border.zip` (`motor.gc`).
9. `session_pair_upload_stop_gs.txt` — canonicalized instruction-socket JSON
   exchanges recorded from `xtool::v2::XtoolV2` for button-press pairing,
   `/v1/device/machineInfo`, MD5-verified `tmp.xf` upload + arm, and Stop.
10. `session_p3_measure_bed_lift.txt` — canonicalized two-pass P3 IR Measure
    wire transcript (`p3_coord` → `p3_ir(true)` → `p3_head_to` → `p3_distance` →
    `p3_head_to(aside)` → `p3_lift_to(target - 1.5)` → `p3_ir(true)` →
    `p3_head_to` → `p3_distance` → `p3_ir(false)` → `p3_head_to(0, 0)`) and the
    bare-bed rejection threshold (`181.85 mm`).

## How they were made

An offline standalone generator compiled outside Beam Bench's Cargo workspace
verified `git rev-parse HEAD` of a local PiLight checkout at
`1aed62f8f55d35d440b793a7b6bc4a7a41de14e7` and invoked unmodified
`xtool::v2`, `pilight_core::xtool_gs`, `pilight_core::xtool_p3`, and
`pilight_core::xtool_v2` functions (with a local loopback TLS-WebSocket mock on
`127.0.0.1:28900` for cases 9 and 10). No vendor binary files, firmware,
drivers, or calibration tables were copied.

Beam Bench has zero runtime or Cargo build dependency on PiLight; `cargo test`
reads only these static text fixtures.

## What they prove, and what they do not

`crates/beambench-xtool/tests/v2_golden.rs` runs the identical inputs through
Beam Bench's `beambench-xtool` framing, `.bgcode` codec, `.xf` / `.bgcode` /
`PROCESSING.zip` compilers, and `V2Client` loopback session and compares the
outputs byte-for-byte (with `preview.jpg` verified separately for valid JPEG
SOI/EOI markers because Beam Bench embeds its own minimal 64x64 white JPEG).

Matching fixtures prove that Beam Bench's wire framing, BCD compression,
container structure, G-code syntax, overscan/backlash/focus math, and session
RPC sequences match the MIT reference. They do not show how a physical xTool V2
machine behaves; physical validation on real hardware by the Beam Bench project
is still pending.
