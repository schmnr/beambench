# TopWisdom `.out` reference fixtures

These fixtures pin Beam Bench's offline TopWisdom `.out` encoder
(`crates/beambench-service/src/ops/offline_exporters.rs`) against the
MIT-licensed PiLight TopWisdom encoder (`pilight_core::topwisdom_job::out`) at
commit `1aed62f8f55d35d440b793a7b6bc4a7a41de14e7` (`v0.32.1`,
<https://github.com/stevemakeseverything/PiLight>, Copyright (c) 2026 PiLight
Developers; used under the MIT license option).

## Fixture format

Each job fixture (`.txt`) stores:

- `CMD <hex>`: every unscrambled (`^ 0x63`) TopWisdom command packet in exact
  wire order, after normalizing only the 21-byte fixed job-name slot at plain
  bytes `8..29` (zero-filled; PiLight writes `b"pilight"` and Beam Bench writes
  `b"beambench"`). The `0xE3 0x02` XOR checksum seeded at `0x2A` is computed
  over the payload after the name slot and verified verbatim on both sides.
- `BYTES <len>`: exact length of the normalized `.out` binary.
- `SHA256 <hex>`: SHA-256 digest of the complete XOR-`0x63` scrambled `.out`
  binary after applying the 21-byte job-name slot normalization.

`refusal_matrix.txt` records the fail-closed refusal cases (grayscale raster,
non-zero Z / focus offset, rotary mode, bed bounds overflow, empty job, and
`> 120` layers).

## How they were generated

Every fixture was generated offline by compiling and running the unmodified
`pilight_core::topwisdom_job::out` encoder (and `pilight_core::plugin` rotary
guard) against a local checkout verified at commit
`1aed62f8f55d35d440b793a7b6bc4a7a41de14e7` on synthetic geometry. No raw vendor
AutoLaser `.out` binaries were copied into Beam Bench, and Beam Bench has zero
runtime or build-time dependency on PiLight.

## What they prove, and what they do not

`crates/beambench-service/tests/topwisdom_golden.rs` runs the identical jobs
through `compile_offline_machine_file_with_metadata` and asserts 100%
byte-for-byte parity on every command packet and on the full normalized `.out`
SHA-256 digest, plus every fail-closed refusal.

These tests prove wire-format parity with the reference encoder (whose output
matches AutoLaser V3.5.4). They do **not** prove physical hardware behavior:
**TopWisdom `.out` export is offline file export only and has never been run on
physical hardware by the project; physical validation is pending.**
