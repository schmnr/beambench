# AlgoLaser USB presets

These version 1 presets cover the listed modules on stock flatbeds with a
GRBL 1.1-compatible USB serial interface. Sources reviewed December 16, 2026.
Physical testing in Beam Bench is pending. The
[Alpha MK2 20W stock preset](algolaser-alpha-mk2-20w.md) has separate evidence.

## Control settings

AlgoLaser's [USB setup guide](https://algolaser.com/blogs/how-to/use-lasergrbl-for-simple-laser-engraving)
specifies 115200 baud, lower-left origin, dynamic power (M4) and a 0–1000
power range. These are family defaults. Confirm the connected controller's
power scale ($30), laser mode ($32=1) and usable travel before use. Beam Bench
retains the detected power scale. The presets use buffered transfer with no
custom job header, footer, pump commands or delay. Homing is off. Switches
and pump control vary with the board and accessories.

## Travel and speed

Each wattage has its own preset. Dimensions are X × Y in mm. The speed
column gives the profile limit in mm/min, using engraving speed where the
manufacturer separately lists travel speed.

| Model and module | X × Y | Speed | Evidence and scope |
| --- | --- | --- | --- |
| DIY KIT MK3 8W, 15W, 20W | 400 × 400 | 15,000 | [Model options](https://algolaser.com/pages/algolaser-diy-kit-mk3-machine-support) and [standard frame](https://algolaser.com/products/algolaser-diy-kit-mk3-diode-laser-engraver). The included pump on some bundles does not establish a control command. |
| DIY KIT MK2 5W, 10W, 20W | 400 × 435 | 12,000 | [Launch specifications](https://algolaser.com/pages/diy-kit-mk2-new-product-launch) list all three standard modules. Use the 20W preset only on that frame. |
| DIY KIT 2W, 5W, 10W | 400 × 400 | 12,000 | [Original DIY KIT table](https://algolaser.com/pages/comparison-of-alpha-and-delta-parameters) lists all three on the same board generation. |
| DIY KIT MINI 2W, 5W, 10W | 300 × 300 | 12,000 | [Supported heads](https://algolaser.com/pages/algolaser-diy-kit-mini-machine-support). The [MINI page](https://algolaser.com/products/certified-refurbished-algolaser-diy-kit-mini-laser-engraver) reverses 300 and 315 between summary and table. Use their common area. The 2W uses the same frame assumption. |
| Alpha 22W | 400 × 400 | 20,000 | [Alpha and Delta comparison](https://algolaser.com/pages/comparison-of-alpha-and-delta-parameters). |
| Alpha MK2 10W | 400 × 400 | 20,000 | [Model support](https://algolaser.com/pages/algolaser-alpha-mk2-machine-support). Use the smaller of [400 × 400](https://www.geotech.ge/shop/laser-machines-algo-laser-11/algolaser-alpha-mk2-10w-345) and [400 × 410](https://gac-store.com/producto/grabadoras-laser-algolaser-alpha-mk2-10w-5244) from resellers. |
| Alpha MK2 40W | 400 × 386 | 20,000 | [Module table](https://algolaser.com/products/algolaser-alpha-mk2-40w-diode-laser-cutter-and-engraver) gives shorter Y travel for the larger head. |
| Delta 22W, 40W | 440 × 415, 425 × 415 respectively | 30,000 | [Delta specifications by module](https://es.algolaser.com/productos/grabador-laser-de-diodo-algolaser-delta-de-22-w). |
| Pixi 3W, 5W, 10W | 100 × 100 | 6,000 | [Diode model table](https://algolaser.com/products/algolaser-pixi-smart-laser-engraver-with-enclosure). |
| Pixi IR 1.5W | 80 × 80 | 6,000 | [Dedicated 1064 nm machine](https://algolaser.com/products/algolaser-pixi-1-5w-1064nm-infrared-smart-laser-engraver-with-enclosure). No source switching. |
| T150 Pro 3W, 6W, 10W | 150 × 150 | 8,000 | [Pro module options](https://algolaser.com/products/algolaser-t150-diode-laser-engraver), [3W guide](https://manuals.plus/asin/B0FSRYY7T1) and [T150 frame specifications](https://manuals.plus/ae/1005009937646981). |

Choose an **Extended** preset only after fitting the specified Y kit and
configuring controller travel. Applying the preset does not write firmware
settings. These entries use the same USB defaults and conservative speed
limits as the corresponding frame family.

| Extended machine | X × Y | Speed | Evidence |
| --- | --- | --- | --- |
| Alpha 22W | 400 × 850 | 20,000 | [Alpha extension kit](https://algolaser.com/products/alpha-extension-kit-%E5%89%AF%E6%9C%AC) |
| Alpha MK2 20W | 400 × 850 | 20,000 | [Extended model](https://algolaser.com/products/alpha-mk2-20-w-extended-diode-laser-engraver-15-7-x-33-5), [kit dimensions](https://www.geotech.ge/shop/algolaser-alpha-mk2-extension-kit-400-850-mm-125) and [current speed table](https://algolaser.com/products/algolaser-alpha-mk2-diode-laser-engraver-algolaser). |
| DIY KIT 2W, 5W, 10W | 400 × 850 | 12,000 | The [original DIY KIT extension](https://algolaser.com/products/algolaser-diy-kit-extension-kit) specifies 400 × 850 for this frame. Use the kit's width in preference to the older FAQ's prospective 800 mm width. |
| DIY KIT MK2 5W, 10W | 400 × 880 | 12,000 | Enable extended kit mode in AlgoOS first. [Extended 10W model](https://algolaser.com/products/diy-kit-mk2-10w-extended-diode-laser-engraver-15-7-x-34-6) and [kit dimensions](https://algolaser.com/products/algolaser-diy-kit-mk2-extension-kit). |

Software tests cover profile application, workspace placement, power mapping
and vector and raster output. USB connection, motion and job completion need
owner validation. Use **Share machine test results** with the exact frame,
module, firmware and any extension identified.
