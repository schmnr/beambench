# Galvo Feasibility Decision

Beam Bench offers **JCZ galvo** (Beta) for JCZ LMC boards
(`9588:9899`) with a fiber, CO2, or UV source, retaining the one-time per-board
safety notice until physical reports are collected. The project has tested the
driver against a virtual board and MeerK40t golden transcripts. Physical
testing is pending.
For connection settings, the one-time notice and known limitations, see
[JCZ Galvo Notes](controller-compatibility.md#jcz-galvo-notes).

## USB identity

Bug reports use the operating system's USB device list. A board can appear
in a report without Beam Bench opening it or selecting a driver. The listing
omits USB serial numbers. Boards that report `9588:9980` require a firmware
loader and the JCZ driver refuses the connection.

## JCZ reference and validation

The Rust backend uses MeerK40t's MIT-licensed JCZ LMC galvo module as an
interoperability reference. The pinned revision and attribution are in
[Third-party notices](../THIRD_PARTY_NOTICES.md#meerk40t-controller-interoperability-reference).
Beam Bench does not distribute vendor firmware, drivers or correction files.

The virtual board tests exercise framing, marking, pause, resume and stop.
The [reference transcripts](../crates/beambench-galvo/tests/jcz_golden/README.md)
compare the bytes sent for fixed jobs against the pinned reference. These
tests cannot establish a physical machine's geometry, pointer alignment or
behavior if the USB connection is lost.

## The One-Time Notice

On the first connection to a board, Beam Bench shows one notice and requires
it to be accepted before initialization. Beam Bench stores this per board so
it survives app updates. Version 0.2.47 also required a pointer dry run and
capped the first mark at 30% power. Both were removed. See
[JCZ Galvo Notes](controller-compatibility.md#jcz-galvo-notes) for board
identification and the limits of software stop.

## Reporting a physical machine test

A report from an owner should identify the machine and the operations
actually tested. Use **Share machine test results** and **Help > Report a
Bug...** from the same session. The test report includes the active profile.
The bug report includes USB identity and board version information.

Include the following in a hardware report.

- Machine model, laser source, wattage, field size and any modifications.
- Stock software and version, the board name reported by the operating system
  and the Beam Bench version.
- Which operations you tested and their outcomes. Distinguish connect and
  reconnect, pointer framing, vectors, fills, pause and resume, stop during
  a job, and app closure while framing. Mark an untested operation as such.
- Measured dimensions, a photo with a scale if available, and any unexpected
  marks, pointer behavior or orientation.

Keep vendor files and lens correction files on the machine owner's computer.

## From Experimental To Supported

The evidence steps mirror the levels in
[`machine-presets.md`](machine-presets.md), where a reviewed owner report
counts as physical-device evidence and the maintainer does not need to own
the machine.

| Step | Adapter status | What it takes |
| --- | --- | --- |
| Ships | Experimental, Emulated evidence | Software, protocol and virtual-board tests pass |
| First reviewed report | Experimental, hardware observed | One complete owner report. The compatibility row names the exact board, source and operations reported |
| Community-tested presets | Experimental | A machine preset can be marked Community-tested from a reviewed report for that exact model. As `machine-presets.md` states, that does not by itself lift the adapter's Experimental status |
| Supported | Supported | Reviewed reports from more than one machine or board revision, together covering every row in the report list above with a pass, including stop mid-job and behavior on app close; no open safety failure in the evidence record; and at least one release shipped after the last protocol-level fix without a new one being reported |

A reviewed report means the owner has read it, it includes the session's
test report and bug report and stated results for each check, and its scope has been
written into the evidence record. Supported is claimed only for the board,
sources and operations the reports cover. CO2 and UV sources on the same
board stay Experimental until someone reports on them. The same rule the
RDC6445G plan sets applies here: one tester completing one job is not
enough.

## Machine families

The stock software and the maker's documentation can help identify a
controller family. Physical test results apply only to the reported board,
source and operations.

| Machine family | Board family | Evidence | Mark |
| --- | --- | --- | --- |
| ComMarker B4 | JCZ LMC | Maker's manual (2024): board appears as USBLMCV2 or USBLMCV4 and then as a BJJCZ device, ships with the board maker's LMC-generation software, JCZ correction file | Confirmed |
| ComMarker B6 | JCZ LMC | Mirror copies of the maker's manual describe a folder for the board maker's software and a JCZ correction file. Not read directly | Inferred |
| ComMarker Omni 1 (UV) | JCZ LMC | Maker's manual (2025): board appears as USBLMCV2 or USBLMCV4 and then as a BJJCZ device, ships with the board maker's LMC-generation software, JCZ correction file | Confirmed |
| ComMarker Omni X and later Omni models | Maker's own board | A retailer comparison says these use a proprietary board. No maker document read | Inferred |
| Monport fiber markers | JCZ, generation not stated | Maker's 50 W manual (2023): controlled by the included JCZ software | Confirmed for the JCZ software, LMC inferred |
| OMTech fiber markers (FMM series) | JCZ, generation not stated | Maker's manual (2024): the JCZ software is the required operating software | Confirmed for the JCZ software, LMC inferred |
| Unbranded desktop and split fiber, CO2 and UV markers sold with the board maker's LMC-generation software | JCZ LMC | The reference project's own description of its coverage, and JCZ's statement of which software generation LMC boards run | Inferred |
| The same, where the board is a clone needing host-loaded firmware | JCZ clone | Reference project's clone loader | Inferred, out of scope |
| LaserPecker LP4 and LP5 | Maker's own G-code controller | Already an Experimental row in `controller-compatibility.md` through the serial adapter, with separate 450 nm and 1064 nm presets | Already available |
| Machines sold with the board maker's DLC-generation software | JCZ DLC | JCZ: that software requires DLC hardware and LMC boards cannot be switched to it | Confirmed |

## Sources

- MeerK40t, [galvo module at commit `76106c5`](https://github.com/meerk40t/meerk40t/tree/76106c5bc54e4a33c9248e9916a0e3009b5bbf5d/meerk40t/balormk),
  MIT license (JCZ LMC USB identity, packet layout, initialization, source
  parameters, pointer, stop, clone-board loading).
- JCZ, [LMC and DLC board overview](https://www.ezcad.com/jcz-laser-control-board-solutions-lmc-dlc-series-for-industrial-laser-engraving/)
  (which software generation each board line runs, SDK for compatible
  projects).
- ComMarker, [B4 user manual](https://orders.commarker.com/wp-content/uploads/2024/05/B4-ComMarker-Users-Manual.pdf),
  file dated 2024-05-10 (driver names, stock software, correction file).
- ComMarker, [Omni 1 5W user manual](https://commarker.com/dist/js/uploads/Machines/OmniSeries/Omni1/Manual/Omni15WUserManual.pdf),
  file dated 2025-03-05 (driver names, stock software, correction file).
- Monport, [Fiber 50W user manual](https://cdn.shopify.com/s/files/1/0591/5128/6471/files/Monport_Fiber_50W_User_Manual_af59b7df-4eb0-46c3-ab15-35f5fd61f81f.pdf),
  file dated 2023-03-20 (stock software).
- OMTech, [FMM-J2MN, J3MN and J6MN manual](https://cdn.shopify.com/s/files/1/0280/0012/4993/files/FMM-J2MN-US_FMM-J3MN-US_FMM-J6MN-US.pdf),
  file dated 2024-03-19 (stock software).
- ComMarker Omni models: a [retailer comparison](https://www.laserbuying.com/blogs/articles/commarker-omni-1-vs-omni-x-vs-omni-xe-which-uv-laser-engraver-is-right-for-you)
  (proprietary board on later models). Weak evidence.

Related controller decisions are in [`ruida-feasibility.md`](ruida-feasibility.md),
[`lihuiyu-feasibility.md`](lihuiyu-feasibility.md),
[`controller-detection-matrix.md`](controller-detection-matrix.md).
