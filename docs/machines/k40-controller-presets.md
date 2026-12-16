# K40 CO2 controller presets

Version 1, documentation-based. Sources checked December 16, 2026.
Physical testing is pending. Identify the board before choosing a preset.
K40 describes a frame sold with several controllers. These entries assume
a standard [40W, 300 × 200 mm work area](https://manuals.plus/ae/1005003093605043).
Verify usable travel, work zero and cooling, then frame with the laser off.
Modified beds, wiring, Z lifts and rotary accessories need separate setup.

| Controller | USB connection | Work zero | Limit (mm/min) |
| --- | --- | --- | --- |
| Lihuiyu M2 Nano | Direct USB | Rear left | 6000 |
| Lihuiyu M3 Nano in M2-compatible mode | Direct USB | Rear left | 6000 |
| VMS Tech LX2b | Serial, 921600 baud | Front left | 6000 |
| VMS Tech LX4s | Serial, 921600 baud | Front left | 6000 |
| Awesome Tech Mini Gerbil 2 (MG2) | Serial, 115200 baud | Rear left | 5000 |
| Awesome Tech Mini Gerbil 3 (MG3) | Serial, 115200 baud | Rear left | 8000 |
| OMTech K40+ Control Card (Smoothieware) | Serial, 115200 baud | Rear left | 6000 |
| Cohesion3D LaserBoard (Smoothieware) | Serial, 115200 baud | Front left | 6000 |
| Cohesion3D Mini (Smoothieware) | Serial, 115200 baud | Front left | 6000 |
| Smoothieboard 4XC | Serial, 115200 baud | Rear left | 6000 |

## Lihuiyu

Use the [M2 board guide](https://forum.makerforums.info/uploads/short-url/A9LPq7ZyivlkC40EwzmM4LyG5Fl.pdf)
and [stock K40 setup](https://bernie.websolutis.com/k40-m2-nano-software-without-board-upgrade/)
to identify the board and check the rear-left origin. Both presets use
the [experimental Nano driver](../lihuiyu-feasibility.md) and binary EGV
packets. Set optical power on the panel. There is no software power scale,
M3-specific PWM or serial baud requirement. Device Settings offers Direct
USB and leaves any older serial port preference unused. Select Absolute
Coordinates or User Origin. The board cannot report current position.

## Smoothieware upgrades

These entries require the [experimental Smoothieware adapter](../controller-compatibility.md),
an identified Smoothieware controller and an enabled laser module. Check
the board firmware and work origin independently of the end switches.
Boards reflashed with GRBL-LPC need a different setup.

- The [OMTech K40+ Control Card manual](https://device.report/manual/2955911)
  specifies Smoothieware over USB and rear-left work zero. This entry is
  specific to the Smoothie card. The K40+ model name alone is insufficient.
- See [Cohesion3D K40 installations](https://cohesion3d.gitlab.io/cohesion3d-googleplus-archives/cats/K40%20and%20other%20Lasers.html)
  and the [LaserBoard upgrade guide](https://www.youtube.com/watch?v=fTDtGjt-IlU).
  The Mini and LaserBoard entries assume front-left work zero with the
  rear home at Y 200. Verify that arrangement on the installed board.
- The [SmoothK40 guide](https://smoothieware.org/blue-box-guide) covers the
  Smoothieboard 4XC conversion with X and Y minimum switches. The preset
  assumes the original rear-left switch position maps to work zero.

115200 is the adapter's serial starting rate. The driver reads the
[configured maximum S value](https://smoothieware.org/laser-cutter-guide.html)
for live output and requires it before compiling jobs. The profile's
nominal S1000 is for offline use. Motion uses speed-proportional power,
explicit S words and M400 boundaries. Homing, Z, rotary, offsets, automatic
air, G0 overscan and custom scripts start off. Tests exercise vector and
raster jobs at 25% on both S1 and S1000 controllers.

## GRBL upgrades

The [LX2b manual](https://manuals.plus/m/4717d8c4fdf24018e725871a5ea109d1467989184b8bcbbaec138fa4319480bf),
[serial setup](https://www.manualslib.com/manual/3535993/Vms-Lx2-Series.html?page=20)
and [LX4s manual](https://manuals.plus/m/29b4f5fcd917d53f1ca3b0cee04f83d5d1ddbd805a8cff0674c707bf30ac5fd5)
specify front-left work coordinates. Check the board's work offset even
with rear switches. The presets leave offsets and controller settings alone.

The [Mini Gerbil settings](https://awesome.tech/what-are-settings/) give the
axis rates and power scale. Use the slower axis as the speed limit and the
smaller standard K40 work area. Check the [installation](https://awesome.tech/installing-the-k40-controller/)
and configured work zero. These entries cover rear-left setups only.
See [Monport](monport-usb-presets.md) for its separate K40 controllers.

Use the GRBL entries with compatible 1.1 laser firmware, buffered transfer,
dynamic power (M4), `$30=1000` and `$32=1`. No automatic homing, air commands,
job scripts, repeated S words or G0 overscan are specified. The 6000 mm/min
limits are conservative starting values, independent of tube power.

Tests cover profile persistence, workspace, vector and raster output, Nano
packets with panel power, Direct USB selection, and GRBL S250 at 25%, M5
and preservation of connected `$30`. See [physical checks](../machine-presets.md).
