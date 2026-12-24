# Genmitsu laser module presets

Version 1, documentation-based. Sources checked December 16, 2026.
Cubiko sources checked December 24, 2026.
Physical testing is pending. Match the frame revision and installed laser.
Use these entries only with GRBL 1.1f or newer in laser mode.

## Dedicated engravers

| Frame | Module | X × Y (mm) | Full scale | Limit (mm/min) |
| --- | --- | --- | --- | --- |
| Kiosk | 1W IR | 100 × 100 | S1000 | 7000 |
| Kortek | 1W IR | 150 × 150 | S1000 | 7000 |
| Jinsoku LC-60A | 10W | 600 × 600 | S10000 | 10000 |

SainSmart lists the [1064 nm module](https://www.sainsmart.com/products/infrared-laser-module)
for both compact frames and the [RFL10](https://www.sainsmart.com/products/10w-compressed-fac-laser-module-with-air-assist-nozzle-for-genmitsu-cnc-laser-machine)
for the LC-60A. These entries keep the [original board and square workspace settings](genmitsu-usb-presets.md).
The IR presets use the lower of the two frame speed limits. Install the
correct module before choosing the preset. No source switching is sent.

## CNC frames equipped with a laser

| Frame | Laser options | Nominal X × Y (mm) |
| --- | --- | --- |
| [3018-PRO](https://www.sainsmart.com/products/genmitsu-3018-prover-v2-upgraded-semi-assembled-cnc-router-kit) | 5.5W | 300 × 180 |
| [3018-PROVer V1](https://www.sainsmart.com/products/sainsmart-genmitsu-cnc-router-3018-prover-kit) | 5.5W | 260 × 155 |
| [3018-PROVer V2](https://www.sainsmart.com/products/genmitsu-3018-prover-v2-upgraded-semi-assembled-cnc-router-kit) | 5.5W | 290 × 180 |
| [Cubiko](https://genmitsu.s3.us-east-1.amazonaws.com/101-60-CUBK/Cubiko_Instruction_EN_DE_JP_250427.pdf) | 5.5W | 145 × 110 |
| [3020-PRO MAX](https://www.sainsmart.com/products/3020-pro-max-v2) | 5.5W | 300 × 200 |
| [3020-PRO MAX V2](https://www.sainsmart.com/products/3020-pro-max-v2) | 5.5W, 10W | 300 × 205 |
| [3030-PROVer MAX](https://www.sainsmart.com/blogs/news/review-of-the-sainsmart-genmitsu-3030-prover-max) | 5.5W, 10W | 300 × 300 |
| [PROVerXL 4030 V1](https://www.sainsmart.com/products/proverxl-4030-v2) | 5.5W | 400 × 300 |
| [PROVerXL 4030 V2](https://www.sainsmart.com/products/proverxl-4030-v2) | 5.5W, 10W | 400 × 300 |
| [PROVerXL 6050 Plus](https://www.sainsmart.com/products/proverxl-4030-v2) | 5.5W, 10W | 600 × 500 |
| [4040-PRO](https://www.sainsmart.com/products/genmitsu-4040-pro-semi-assembly-desktop-cnc-machine-for-carving-and-cutting) | 5.5W, 10W | 400 × 400 |
| [4040-RENO](https://www.sainsmart.com/products/genmitsu-4040-pro-semi-assembly-desktop-cnc-machine-for-carving-and-cutting) | 5.5W | 400 × 380 |
| [4040-PRO MAX](https://www.sainsmart.com/products/4040-pro-max) | 10W | 400 × 400 |

The module combinations follow the manufacturer's [compact 5.5W](https://www.sainsmart.com/products/compressed-spot-fixed-focus-fac-laser-module-for-3018-cnc-3020-pro-max),
[5.5W FAC](https://www.sainsmart.com/products/compressed-spot-fixed-focus-laser-module-with-air-assist-nozzle)
and RFL10 listings. The Cubiko uses its
[CFL55-33 module](https://docs.sainsmart.com/article/b5lbzd1v87-cubiko-laser-installation-guide). Use the matching bracket and controller from the
[installation guide](https://docs.sainsmart.com/article/1z4ikdh3rb-cnc-and-laser-module-installation-guide).
Only XY laser jobs are covered. Check clearance with the mounted head and
clamps. Reduce the workspace to measured travel and frame with the laser
off. The 1000 mm/min limit is a conservative starting choice for all
conversions. It is independent of spindle RPM.

Verify [laser mode](https://docs.sainsmart.com/article/wzvu9798tc-genmitsu-3018-pro-5-5-w-laser-module-user-guide),
[work zero and power scale](https://docs.sainsmart.com/article/9m0rbnw6k1-introduction-to-cnc-for-a-total-novice-tuning-gbrl-settings)
and [serial speed](https://docs.sainsmart.com/article/7c20d7zaw3-how-to-install-candle-grblcontrol-for-windows).
CNC entries assume S1000. Spindle configurations can have different
values. Earlier 57600 baud revisions and replacement boards are excluded.

## Shared setup

Use buffered USB at 115200 baud, front-left work zero, dynamic power (M4),
`$32=1` and a verified `$30`. Presets leave controller settings alone.
Homing and automatic air assist default off, with no scripts, repeated S
words or G0 overscan. Tests cover applying and reopening profiles, workspace
placement, vector and raster output, S250 or S2500 at 25%, M5 and connected
power scale preservation. See the [physical checks](../machine-presets.md).
