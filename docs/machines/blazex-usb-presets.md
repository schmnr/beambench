# BlazeX USB presets

Version 1, documentation-based. Sources checked December 16, 2026.
Physical testing is pending. Choose the installed module on a stock XY frame.

| Model | Heads | X × Y (mm) | Limit (mm/min) |
| --- | --- | --- | --- |
| M3 | 3W, 5W, 1W IR | 200 × 150 | 7000 |
| M3 Pro | 5W, 10W, 1W IR | 200 × 150 | 7000 |
| M2 Pro | 5W, 10W, 20W, 1W IR | 300 × 300 | 6000 |

The [M3 manual](https://device.report/m/03ddd75342f06cb8c7f0705811693c2583677bae57e3ec325f5ada8a39e769bc)
lists the head options and USB connection. Use the axis order and speed
limit from the existing [M3 10W setup](blazex-m3.md). That preset retains
its separate homing and network guidance.
The [M3 Pro specifications](https://blazexlaser.com/products/blazex-m3-pro-laser-engraver-and-cutter-1)
and [dual kit](https://blazexlaser.com/products/blazex-m3-pro-dual-laser-engraver-and-cutter)
describe interchangeable heads. The [M2 Pro manual](https://device.report/m/74189618e894ce3ac22e4f030dd41f53bb20517769de7dc0f8b1e1dd92e96159)
covers the 300 mm square frame, GRBL setup and blue modules. The
[M2 Pro listing](https://blazexlaser.com/products/blazex-m2-pro-laser-engraver-and-cutter)
also offers a 1064 nm infrared module. Selecting an IR preset sends no
head-switch command. Verify the installed head before use.

These entries cover GRBL 1.1f or newer with buffered USB serial, 115200 baud,
front-left work zero and S1000. These are conditional starting settings from
the M3 family. The manuals do not establish them for every firmware revision.
The M2 Pro limit is a conservative software choice. Verify travel, zero,
`$30` and `$32=1` before using dynamic power (M4). Homing and air assist
default off. There are no job scripts, repeated S words or G0 overscan.
Network links, rotary kits, extended beds and galvo controllers are outside
this scope.

Tests cover applying and reopening the profile, workspace placement,
vector and raster output, S250 at 25%, M5 and connected power scale
preservation. See the [physical checks](../machine-presets.md).
