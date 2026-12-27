# Laser Tree K1 USB presets

Version 1 covers the stock GRBL 1.1 frames below. These presets are based
on manufacturer documentation checked on 27 December 2026. Physical testing
with Beam Bench is pending. Choose by frame and head together. A Laser Tree
module on another frame does not identify its controller or work area.

| Preset | Stock frame | Work area | Manufacturer setup |
| --- | --- | --- | --- |
| `lasertree_k1_mini_10w` | K1 Mini 10 W | 300 × 300 mm | [Mini manual, pp. 20–21, 26](https://cdn.shopify.com/s/files/1/0549/7500/4823/files/K1_Mini_User_Manual-US.pdf?v=1722505859) |
| `lasertree_k1_mini_plus_20w` | K1 Mini Plus 20 W | 400 × 800 mm | [Mini Plus manual, pp. 14, 16–17, 22](https://cdn.shopify.com/s/files/1/0549/7500/4823/files/K1_MINI_PLUS_K1-4080_20W.pdf?v=1775816465) |
| `lasertree_k1_pro_30w`, `lasertree_k1_pro_40w` | K1 Pro 30 W or 40 W | 400 × 400 mm | [Pro manual, pp. 21, 23–24, 29](https://cdn.shopify.com/s/files/1/0549/7500/4823/files/K1_PRO_User_Manual-US.pdf?v=1722504291) |

Use USB serial at 115200 baud, buffered transfer and the front-left origin.
The Pro setup text specifies 400 × 400 mm but a screenshot shows 300 × 300 mm.
Check actual travel and controller limits (`$130`, `$131`) before framing
with the laser off. Reduce the workspace if needed.

The initial scale is S1000 at 100%. A valid connected `$30` takes precedence.
Verify `$32=1` for [dynamic M4](https://github.com/gnea/grbl/wiki/Grbl-v1.1-Laser-Mode).
The 6000 mm/min starting limit is a conservative profile setting. Choose
material settings separately. Homing, automatic air commands and custom
job headers and footers are off. Check any switches, pumps, extension rails
or replacement boards separately. Network control is outside these presets.
