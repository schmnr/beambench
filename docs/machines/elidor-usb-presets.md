# ELIDOR Z6 USB presets

Version 1, documentation-based. Sources checked December 16, 2026.
Physical testing of both presets is pending.

The [Z6 product guide](https://manuals.plus/ae/1005007448907948) lists
6W and 12W heads, 300 × 300 mm travel and a 10000 mm/min limit.
Both entries cover the stock two-axis frame with GRBL 1.1f or newer in
laser mode. Wi-Fi, modified boards and rotary accessories are outside scope.

A Beam Bench connection report identified a Z6 running GRBL 1.1h over
USB at 115200 baud with 300 mm travel on both axes. Its profile used
front-left origin, buffered transfer, dynamic power and S1000. The report
did not establish head wattage or successful cutting. An independent
[Z6 controller readout](https://www.mundotecnico.info/viewtopic.php?t=27946)
also gives `$30=1000`, 300 mm travel and the same speed limits, but shows
laser mode disabled. Verify `$32=1` and the actual `$30` before use.
Applying a preset does not write controller settings.

Both entries use M4. Homing and automatic air assist start off. No job
scripts, repeated S words or G0 overscan are added. Tests cover preview,
application, placement, vector and raster output (S250 at 25%), M5 and
preservation of connected `$30`. See the [physical checks](../machine-presets.md)
before reporting a tested configuration.
