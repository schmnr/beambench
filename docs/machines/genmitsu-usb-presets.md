# Genmitsu USB presets

Version 1, documentation-based. Sources checked December 16, 2026.
Kintix sources checked December 24, 2026.
Physical testing is pending. These cover stock flatbeds running GRBL 1.1f
or newer in laser mode over USB. Select the LC-40 only on a controller
already running compatible GRBL firmware. Its proprietary mode is outside
this scope.

| Model | Head | X × Y (mm) | Full scale | Limit (mm/min) |
| --- | --- | --- | --- | --- |
| Kiosk | 2.5W, 5W, 10W | 100 × 100 | S1000 | 12000 |
| Kortek | 2.5W, 5W, 10W | 150 × 150 | S1000 | 7000 |
| Kintix | 5W, 10W | 200 × 100 | S1000 | 90000 |
| L8 | 20W | 400 × 400 | S1000 | 40000 |
| L8 | 40W | 390 × 390 | S1000 | 40000 |
| Jinsoku LE-1620 | 5.5W | 160 × 200 | S1000 | 4000 |
| LE5040 | 5.5W | 500 × 400 | S1000 | 6000 |
| Jinsoku LC-40 | 5.5W, 10W | 395 × 365 | S10000 | 6000 |
| Jinsoku LC-50 Plus | 10W | 500 × 400 | S10000 | 20000 |
| Jinsoku LC-60A | 5.5W | 600 × 600 | S10000 | 10000 |

## Model differences

- [Kiosk specs](https://www.sainsmart.com/products/kiosk-laser) and
  [device files](https://docs.sainsmart.com/article/25j0vsjgft-kiosk)
  establish the square workspace, GRBL, unmirrored axes, 115200 baud and
  S1000. The [Kortek download](https://docs.sainsmart.com/article/uagwlp6yz3-kortek)
  contains a Kiosk configuration. Use the common connection defaults but
  discard its 100 mm dimensions. The [Kortek product page](https://www.sainsmart.com/products/kortek-laser)
  gives both 200 × 150 and 150 × 200. The manual (page 9) gives 150 × 200.
  Limit both axes to their shared 150 mm until travel is confirmed.
- The [Kintix manual](https://genmitsu.s3.dualstack.us-east-1.amazonaws.com/101-60-KX/Grenmitsu_Kintix_Laser_Machine_User_Manual_2510.pdf)
  gives the engraving area, speed, 115200 baud, bottom-left origin and
  `$32=1`. A connected 10W machine reported 200 × 100 mm travel, S1000 and
  laser mode on. The manual homes the machine before engraving. Home it with
  the machine's button or enable homing after a laser-off check.
- The [L8 manual and USB profile](https://docs.sainsmart.com/article/1wosao83f2-genmitsu-l-8-resources)
  give the same serial and power settings. Use the smaller 40W area on
  manual page 6 in place of the generic 400 mm square. See the
  [L8 specifications](https://www.sainsmart.com/products/l8-laser-engraver)
  for the speed limit.
- The [LE5040 setup guide](https://docs.sainsmart.com/article/107ccyrnrk-le-5040-quick-start-guide-with-laser-grbl)
  supplies the scale and connection. Set a lower-left work origin for
  [this frame](https://www.sainsmart.com/products/genmitsu-le5040-cnc-laser-engraver-machine).
  LE5040 and LC-40 use conservative starting speed limits.
- The [LC-40 manual](https://docs.sainsmart.com/article/hy1vjck0oj-genmitsu-jinsoku-lc-40-resources)
  (pages 13, 24 and 30–31) identifies the GRBL setup, 115200 baud, S10000
  and front-left origin. Use the [engraving area](https://www.sainsmart.com/products/jinsoku-lc40-laser-engraver-wireless-control-candle-support)
  in preference to the motion envelope or generic setup screenshots.
- The [LC-50 Plus manual](https://docs.sainsmart.com/article/6t200ozryy-lc-50-plus)
  (pages 8, 35–36 and 39) and
  [LC-60A manual](https://docs.sainsmart.com/article/jgowlml0e8-genmitsu-lc-60-a-resources-page)
  (pages 25 and 55) specify front-left origin and S10000.
  Use the [LC-60A connection guide](https://docs.sainsmart.com/article/dy2nopne19-genmitsu-lc-60-a-quick-start-guide)
  for baud and the explicit manual setting for full scale.
- The [LE-1620 specifications](https://www.sainsmart.com/products/genmitsu-jinsoku-le-1620-portable-single-arm-laser-engraver)
  identify the GRBL 5.5W frame. The [manual](https://s3.us-east-1.amazonaws.com/s3.image.smart/download/101-60-JLE1620/Genmitsu_Jinsoku_LE-1620_EN_DE_Manual_20210526_V1.0.pdf)
  on printed page 4 specifies X 160 and Y 200 mm.
  The [quick-start guide](https://docs.sainsmart.com/article/iqzaz8bt1z-jle-1620-single-arm-laser-quick-start-guide-with-laser-grbl)
  specifies 115200 baud but its focus-button percentages are inconsistent.
  The manufacturer's [sample job](https://drive.google.com/file/d/1jFSRobbmF2xmCpoJM3jwoZHyeEbGAzN3/view)
  uses M4 with S700 at 70% and S600 at 60%. This establishes S1000 for
  that configuration. Its highest test feed is 4000 mm/min, used here
  as a starting limit. The sample positions relative to the current head
  location. For absolute jobs, establish a front-left work zero and check
  travel with the laser off. Exclude rotary setups.

## Connection and checks

All entries use buffered USB at 115200 baud, front-left origin and dynamic
power (M4). Verify `$30` and `$32=1` before use. Homing and automatic air assist
start off, including where a factory file enables homing. No job scripts,
repeated S words or G0 overscan are added. IR, rotary and extension kits
are outside this scope.

Software tests cover preview, application, workspace placement, vector and
raster output (S250 or S2500 at 25%), M5 and preservation of connected
`$30`. Each configuration still needs [physical checks](../machine-presets.md).
