# xTool S1 USB presets (Experimental)

- Evidence level: Documentation-based — physical testing pending. The project
  has not yet run these presets on a physical xTool S1.
- Sources checked: December 22, 2026.
- Scope: stock xTool S1 enclosed gantry with 10 W, 20 W, or 40 W blue-diode
  laser modules over USB serial, flat work only, 498 × 319 mm working area.
- Physical testing: not run. No xTool S1 machine was connected.

## Models and defaults

| Model | Preset ID, version 1 | Workspace X × Y | Baud | Power | Transfer mode |
| --- | --- | --- | --- | --- | --- |
| xTool S1 (10W, USB) | `xtool_s1_10w` | 498 × 319 mm | 115200 | S1000 | Synchronous (one line at a time) |
| xTool S1 (20W, USB) | `xtool_s1_20w` | 498 × 319 mm | 115200 | S1000 | Synchronous (one line at a time) |
| xTool S1 (40W, USB) | `xtool_s1_40w` | 498 × 319 mm | 115200 | S1000 | Synchronous (one line at a time) |
| xTool S1 (2W 1064nm IR, USB) | `xtool_s1_2w_ir` | 470 × 305 mm | 115200 | S1000 (M3) | Synchronous (one line at a time) |

All four presets use the existing GRBL serial adapter (`grbl`), rear-left
(`TopLeft`) origin, `S1000` (dynamic `M4` on blue-diode presets, constant `M3`
on the 2W 1064 nm IR preset), no automatic homing, no air-assist commands, and
empty job header/footer by default. The profile speed limit is the
manufacturer's published maximum working speed, 36000 mm/min (600 mm/s); it is
an upper limit only, not a material recommendation.

### Optional opt-in startup header

If a specific S1 firmware revision requires explicit job-mode startup commands
over USB, you can optionally test the documented startup header (sourced from
MIT-licensed `PiLight@1aed62f`, `crates/core/src/plugin.rs:194-196`) in
**Custom G-code Header**:

```gcode
$L
M109 S1
M96 S0
M110 X1Y1Z1
M7 S1
```

All `xtool_s1_*` presets leave **Custom G-code Header** blank by default and
remain **Experimental** until physical owner captures confirm startup and
status behavior on real S1 hardware.

## Setup and transfer-mode rationale

USB support for the xTool S1 is **Experimental**. Try a low-power test on scrap
material first and supervise the machine throughout the job. Close xTool Studio
or any other controller software before connecting.

- **Synchronous transfer (`TransferMode::Synchronous`)**: Each G-code line waits
  for its `ok` acknowledgement before the next line is sent. Older xTool serial
  firmwares do not consistently follow standard GRBL 128-byte character-counting
  receive windows over USB, so sending one line at a time avoids receive-buffer
  overruns and dropped moves while keeping Pause and Stop responsive.
- **Completion barrier**: Beam Bench does not treat the final line's `ok` alone
  as job completion; buffered moves can keep burning after transmission finishes.
  Completion requires the machine to report Idle after the final acknowledgement
  (and `[MSG:Pgm End]` messages are accepted without error).
- **Conservative defaults**: Homing (`$H`), automatic air assist (`M7`/`M8`/`M9`),
  and custom job headers/footers remain off until verified on physical hardware.

## Published specification evidence

- Published xTool S1 hardware specifications establish the 498 × 319 mm diode
  working area, the 10 W / 20 W / 40 W interchangeable blue-diode laser modules,
  and the 600 mm/s (36000 mm/min) maximum processing speed.
- Beam Bench's `xtool_d1` native USB runtime (`crates/beambench-xtool/src/d1_serial.rs`)
  remains strictly scoped to the documented D1 (`V40.30.*`) and D1 Pro
  (`V40.31.*`) firmware families and fails closed on unknown firmware versions
  rather than guessing S1 native protocol commands without a hardware capture.

## Explicit unknowns and out-of-scope features

- **USB serial vs. Wi-Fi / V2 protocol**: Physical USB serial responses
  (startup banner, `$$` settings support, realtime `?` status reports, and
  `[MSG:Pgm End]` timing across S1 firmware revisions) have not been captured on
  a physical unit. Wi-Fi and xTool V2 network transports are not covered by
  these USB presets.
- **Native S1 hardware controls**: Auto-focus / pin-point positioning, lid and
  flame interlocks, physical start/resume button workflows, and firmware-specific
  framing shortcuts are untested and not configured.
- **Accessories and alternate modules**: The 1064 nm infrared module (which has
  a smaller working area and different beam characteristics), rotary attachment
  (RA2 Pro), automatic conveyor feeder, and automatic air-assist pump are out
  of scope and untested.

## Physical validation still needed

Before changing the status from Documentation-based to Community-tested, submit
a report through **Share machine test results** in Beam Bench (or a GitHub test
report) covering:

1. Exact S1 module wattage, firmware version, OS, and Beam Bench version.
2. USB serial connection, startup banner, and whether `$$` and `?` status
   queries respond cleanly.
3. Laser-off jog and frame direction/distance checks against the 498 × 319 mm
   rear-left workspace.
4. Small low-power vector and raster jobs, verifying completion timing (whether
   Pause and Stop stay active until motion finishes and whether `[MSG:Pgm End]`
   is emitted).
5. Pause/resume, cancel/output-off, and disconnect/reconnect behavior.
