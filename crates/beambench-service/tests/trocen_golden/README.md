# Trocen `.ud5` reference fixtures

These fixtures pin Beam Bench's offline Trocen `.ud5` encoder
(`crates/beambench-service/src/ops/offline_exporters.rs`) against the
MIT-licensed PiLight Trocen encoder (`pilight_core::trocen_job::ud5`) at commit
`1aed62f8f55d35d440b793a7b6bc4a7a41de14e7` (`v0.32.1`,
<https://github.com/stevemakeseverything/PiLight>, Copyright (c) 2026 PiLight
Developers; used under the MIT license option).

## Fixture format

Each job fixture (`.txt`) stores:

- `CMD <hex>`: every unscrambled (`^ 0x7D`) Trocen command packet in exact wire
  order, with no normalization.
- `PREVIEW <208|136> LEN <bytes> NON_EMPTY <n> COUNTS <layer:pixels,...> SHA256 <hex>`:
  compact structural summary and exact SHA-256 digest of the `208 × 208`
  (`0xD2`) and `136 × 136` (`0xD3`) panel preview bitmaps (where `0x7F` marks
  empty pixels and `0..120` mark layer indices).
- `BYTES <len>`: exact byte length of the full XOR-`0x7D` scrambled `.ud5`
  binary.
- `SHA256 <hex>`: exact SHA-256 digest of the complete unmodified XOR-`0x7D`
  scrambled `.ud5` binary (100% byte-for-byte equality with zero normalization).

`refusal_matrix.txt` records the fail-closed refusal cases (grayscale raster,
non-zero Z / focus offset, rotary mode, bed bounds overflow, empty job, and
`> 120` layers).

## How they were generated

Every fixture was generated offline by compiling and running the unmodified
`pilight_core::trocen_job::ud5` encoder (and `pilight_core::plugin` rotary
guard) against a local checkout verified at commit
`1aed62f8f55d35d440b793a7b6bc4a7a41de14e7` on synthetic geometry. No raw vendor
LaserCAD `.ud5` binaries were copied into Beam Bench, and Beam Bench has zero
runtime or build-time dependency on PiLight.

## What they prove, and what they do not

`crates/beambench-service/tests/trocen_golden.rs` runs the identical jobs
through `compile_offline_machine_file_with_metadata` and asserts 100%
byte-for-byte parity on every command packet, both panel preview bitmaps, and
the full `.ud5` SHA-256 digest, plus every fail-closed refusal.

These tests prove wire-format parity with the reference encoder (whose output
matches LaserCAD V8.29.6). They do **not** prove physical hardware behavior:
**Trocen `.ud5` export is offline file export only and has never been run on
physical hardware by the project; physical validation is pending.** Older
AWC608/AWC708 compatibility has not been confirmed on hardware.
