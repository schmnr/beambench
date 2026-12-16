# Carverall USB presets

Version 1, documentation-based. Sources checked December 16, 2026.
Physical testing is pending. These cover stock XY frames with GRBL 1.1f
or newer in laser mode. Match the installed module and the X and Y travel
before applying a preset.

| Model | Installed module | X × Y (mm) |
| --- | --- | --- |
| K15 Pro | 5W, 7W, 10W, 12W or 1W IR | 200 × 300 |
| A1 Pro | 5W, 7W, 10W or 12W | 100 × 100 |
| A1 Pro | 1W IR | 100 × 95 |
| X1 Pro (JL9) | 20W | 300 × 300 |

## Settings and sources

Use the [manufacturer's user guides](https://www.carverall.com/pages/carverall-user-guides)
for the controller settings. All three specify USB serial, front-left work
zero, 115200 baud, S1000 and synchronous transfer. Beam Bench waits for
each acknowledgement. Check `$30`, `$32=1` and actual travel. These presets
use dynamic power (M4) and a conservative 6000 mm/min limit. Homing and
automatic air commands start off. No job scripts, repeated S words or G0
overscan are added. Choosing IR does not switch a module electronically.

- The [K15 Pro manual](https://drive.google.com/file/d/1m4DUpkrXm_Gu2nHw3ZE_r0WBT_UnhkOU/view)
  (Spanish PDF pages 7, 34 and 37) gives X as 200 and Y as 300. The
  [product page](https://www.carverall.com/products/k15-pro-laser-engraver)
  lists the longer side first. The [earlier module list](https://www.carverall.com/en-br/blogs/carverall-k15pro/unlock-creativity-with-the-carverall-k15-pro-laser-engraver)
  includes the 5W, 10W and 1W options.
- The [A1 Pro manual](https://drive.google.com/file/d/1HOX7vNxh4b5aTxbDxH4Z0n7v0vxKvHfj/view)
  (PDF pages 6, 26 and 29) gives separate blue and infrared areas. Use
  these over the generic device screenshot and larger advertised square.
  The [current models](https://www.carverall.com/products/carverall-a1pro-laser-engraver)
  include 7W, 12W and IR. Earlier [5W](https://www.laserengravercentral.com/carverall/carverall-a1-pro-5w-laser-engraver/)
  and [10W](https://www.youtube.com/watch?v=nxAt8v3ZAJ4) machines use the
  100 mm square frame.
- The [X1 Pro manual](https://drive.google.com/file/d/1QHvZPtewWXB1WxZmPq3oWHJZoGOUIwXX/view)
  (PDF pages 7, 40 and 43) and [JL9 specifications](https://www.carverall.com/products/x1pro-laser-engraver)
  agree on the square workspace. This entry covers the documented 20W head.

Wi-Fi, rotary accessories, the Xmax1, C1 and galvo products need separate
controller and travel verification. Tests cover the profile preview,
persistence, workspace, synchronous transfer setting, vector and raster
output, S250 at 25%, M5 and preservation of a connected controller's power
scale. See the [physical checks](../machine-presets.md).
