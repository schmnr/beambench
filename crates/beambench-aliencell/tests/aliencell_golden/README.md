# Aliencell Wi-Fi reference fixtures

These files pin Beam Bench's Aliencell Wi-Fi adapter (`beambench-aliencell`)
against the MIT-licensed PiLight reference modules at commit
`1aed62f8f55d35d440b793a7b6bc4a7a41de14e7`
(<https://github.com/stevemakeseverything/PiLight>, Copyright (c) 2026 PiLight
Developers, used under its MIT license option).

No third-party vendor binaries, firmware, material libraries, or lens
calibration tables are included. Every fixture was generated deterministically
from the reference's MIT Rust modules alone.

## Fixtures

- `zmtp_codec_and_fields.txt` — ZMTP 3.1 NULL greeting, `REQ` / `SUB` `READY`
  and `SUBSCRIBE` command frames, `PING` / `PONG` round-trip, and binary
  `Fields` codec wire payloads for `GetAllInfo`, `WalkBorder`, `ExecFile`,
  `CancelReadyTask`, `TakePhoto`, `Events` (`EVENT_REFUSED = 0x1731e7`),
  `Status`, and `RealtimeData` (`d.task_exec_seconds` as `i64`).
- `al_job_vector_rect.txt` — `.al` ZIP archive manifest, `border.gcode`,
  `work.gcode`, `al_info.json`, and decoded preview PNG RGBA SHA-256 digests
  for the recorded `47.033 × 36.771 mm` rectangle (`27.3%`, `400 mm/s`).
- `al_job_raster_and_multi_layer.txt` — mixed multi-layer job (bidirectional
  raster fill with `S0` overscan and fractional coordinates + outer vector cut
  perimeter), verifying relative-from-bbox-corner rounding (`< 0.0006 mm` drift),
  `WORK_START` / `WORK_END` blocks, `al_info.json` summary ranges, and preview
  PNG pixel digests.
- `http_multipart_upload.txt` — MD5 digests and normalized raw HTTP/1.1
  `POST /Gcode/upload` and `POST /ALFile/upload` multipart bodies captured from
  the reference client against a loopback HTTP recorder.
- `dual_camera_affine_mapping.txt` — `PHOTO_LEFT`, `PHOTO_RIGHT`, and
  `PHOTO_JOIN_X = 312.0` affine coordinate mapping across 19 bed points, plus
  deterministic synthetic dual-camera stitching (`photos_to_bed`) and
  single-camera bed scaling (`photo_over_bed`) dimensions, pixel samples, and
  SHA-256 digests.
- `safety_stop_gating.txt` — Beam Bench's fail-closed `PhysicalStopRequired`
  and `UnsupportedOverWifi` safety matrix extending the reference: verifies
  that software `stop()` cancels only a live-confirmed armed task (state `4`)
  and fails closed without emitting unverified wire commands in every running,
  preparing, paused, finishing, framing, uploading, photo, unknown, or
  disconnected state.

## How they were made

An offline generator outside Beam Bench's Cargo workspace compiles unmodified
`pilight_core::aliencell` (`crates/core/src/aliencell.rs`) and unmodified
`src-tauri/src/aliencell.rs` from a local checkout verified with
`git rev-parse HEAD` to start with `1aed62f`, runs each codec, job packager,
camera transform, and loopback ZMTP/HTTP recorder, and writes the six text
fixtures above. Beam Bench has zero runtime or build dependency on PiLight;
`cargo test -p beambench-aliencell` runs completely standalone.

## What they prove, and what they do not

`crates/beambench-aliencell/tests/aliencell_golden.rs` runs the same inputs
through Beam Bench's `beambench-aliencell` crate and checks byte-for-byte wire,
archive, multipart upload, MD5, and pixel parity (with only the intentional
`software_product` string `"Beam Bench"` vs `"PiLight"` in `al_info.json` and
dynamic multipart boundary/session UUID normalized).

They do not show how a physical Aliencell machine behaves. Beam Bench has never
been run on a physical Aliencell controller, and Aliencell Wi-Fi remains
**Experimental** because the Wi-Fi protocol has no software Stop command once a
job is running or paused.
