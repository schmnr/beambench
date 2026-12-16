# NEJE USB frame presets

Version 1, documentation-based. Sources checked December 16, 2026.
Physical testing is pending. Choose the frame and verify its travel with
the installed module. A 5W module alone does not identify a NEJE 5 frame.
These entries cover stock two-axis operation in GRBL 1.1f or later with
laser mode enabled. They exclude proprietary control, bridges, rotary
axes, Z motion, custom extensions and the non-GRBL Master 2 Mini.

**Master 2 and Master 2S** — NEJE's
[Master 2](https://neje.wiki/doku.php?id=nejelaser_master_2) and
[Master 2S](https://neje.wiki/doku.php?id=nejelaser_master_2s) manuals
warn that the acceleration sensor is inactive in GRBL mode.

| Frame | X × Y (mm) | USB baud |
| --- | --- | --- |
| Master 2, Master 2S | 170 × 170 | 38400, 115200 respectively |
| Master 2 Plus, Master 2S Plus | 255 × 420 | 38400, 115200 respectively |
| Master 2 Max, Master 2S Max | 810 × 460 | 38400, 115200 respectively |
| [3](https://neje.wiki/doku.php?id=neje_3) | 170 × 170 | 115200 |
| [3 Plus](https://neje.wiki/doku.php?id=neje_3_plus) | 255 × 420 | 115200 |
| [3 Pro](https://neje.wiki/doku.php?id=neje_3_pro) | 400 × 410 | 115200 |
| [3 Max](https://neje.wiki/doku.php?id=neje_3_max) | 810 × 460 | 115200 |
| [Max 4](https://neje.wiki/doku.php?id=neje_win) | 750 × 460 | 115200 |
| [Max 4 V2](https://neje.wiki/doku.php?id=neje_max4_v2) | 720 × 450 | 115200 |
| [Max 4 V2+ Extended](https://neje.wiki/doku.php?id=neje_max4_v2) | 720 × 1030 | 115200 |
| 5 | 170 × 170 | 115200 |
| 5 Plus | 260 × 400 | 115200 |
| 5 Pro | 360 × 360 | 115200 |

## Frame and firmware differences

- NEJE's [serial setup guide](https://neje99.com/faq/how-to-work-with-lasergrbl.html)
  recommends 38400 baud for Master 2 and 115200 for Master 2S.
  Verify the installed firmware's rate. The shared instructions include a
  255 × 420 example. Use [170 × 170](https://endurancelasers.com/data/neje-master-2s/)
  on the small frame. For the Plus, choose the smaller 420 mm depth in
  the shared instructions over the 440 mm in the
  [Plus guide](https://neje.wiki/doku.php?id=nejelaser_master_2_plus).
  The [Max guide](https://neje.wiki/doku.php?id=nejelaser_master_2_max)
  identifies the long axis as X.
- The linked NEJE 3 and Max 4 setup guides above give X and Y explicitly.
  Only the V2+ entry includes the longer rails. NEJE's
  [frame comparison](https://neje.shop/pages/purchase-guide) lists the
  5 series sizes and its [5 series controller](https://neje.shop/products/neje-5-series-laser-motion-control-system-kit)
  supports GRBL. Use the [family USB setup](https://neje.wiki/doku.php?id=neje_win)
  for front-left origin and 115200 baud on newer frames.
- Use S1000 per the [GRBL output guide](https://neje99.com/faq/how-to-test-laser-at-grbl.html)
  and [controller scale discussion](https://forum.neje99.com/t/30-and-s-value-max-issue/8598).
  Verify `$30` and `$32=1`. Each frame starts at a conservative 6000 mm/min.
  These limits do not prescribe material settings.

## Checks

All entries use buffered transfer and dynamic power (M4). Homing and
automatic air assist start off. Optional exhaust and pump relays are left
unassigned. No job scripts, repeated S words or G0 overscan are added.
Tests cover preview, application, placement, vector and raster output
(S250 at 25%), M5 and preservation of a connected controller's power scale.
[Physical checks](../machine-presets.md) remain open for every frame.
