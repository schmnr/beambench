# Snapmaker 2.0 USB laser presets

Version 1 covers the listed 2.0 frames with a stock 20 W or 40 W laser
module. These presets are based on manufacturer documentation checked
on 27 December 2026. Physical testing with Beam Bench is pending.

| Frame | Laser work area | Preset IDs |
| --- | --- | --- |
| A250, A250T, F250 | 230 × 250 mm | `snapmaker_2_a250_20w`, `snapmaker_2_a250_40w` |
| A350, A350T, F350 | 320 × 350 mm | `snapmaker_2_a350_20w`, `snapmaker_2_a350_40w` |

Use the [laser module specifications](https://wiki.snapmaker.com/en/general/manual/technical_specifications_of_laser_module)
and [frame compatibility table](https://www.snapmaker.com/snapmaker-20w-and-40w-laser-module-with-air-assist)
for the work area. The generic 400 × 400 mm in the manufacturer's
[20 W settings](https://s3.ap-northeast-1.amazonaws.com/wiki.snapmaker.com/download/snapmaker-2.0-20w-v1.lbdev)
and [40 W settings](https://s3.ap-northeast-1.amazonaws.com/wiki.snapmaker.com/download/snapmaker-2.0-40w-v1.lbdev)
exceeds the travel of both frames. Check the fitted module and follow
the [three-axis setup guide](https://wiki.snapmaker.com/en/Snapmaker_2/manual/qsg_for_3-axis_20w_40w_laser)
for focus and air assist.

Choose Snapmaker 2.0 over USB serial at 115200 baud. The adapter checks the
firmware identity and waits for command acknowledgements. It uses dynamic
power with an S value on each marking move and S255 for full scale. The
6000 mm/min profile limit is a starting point. Select power and speed for
your material. Homing on connect, automatic air commands and custom job
headers and footers are off. Reconnect after cancelling a job.

Use the laser spot as the alignment reference for front-left work zero.
The two heads have different crosshair offsets. Beam Bench applies neither
offset. Check the outline with emission off before running. These presets
exclude rotary setups, other heads, Ray, Artisan and network operation.
