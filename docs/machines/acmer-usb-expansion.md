# Additional ACMER USB presets

Version 1, documentation-based. Sources checked December 16, 2026.
Physical testing is pending. Use the stock two-axis frame and named head
with GRBL 1.1f or later in laser mode. Only the two L60 entries include an
extension. The [earlier ACMER record](acmer-usb-presets.md) covers the
dual-source P3 and smaller P1 S Pro heads.

| Model | Output | X × Y (mm) | Origin | Limit (mm/min) |
| --- | --- | --- | --- | --- |
| S1 | 2.5W, 3.5W, 6W | 130 × 130 | Front left | 10000 |
| K1 | 2.5W, 3.5W, 7W, 12W | 150 × 150 | Front left | 10000 |
| P1 | 10W | 400 × 410 | Rear left | 10000 |
| P1 | 20W | 390 × 385 | Rear left | 10000 |
| P1 L60 | 10W | 400 × 800 | Rear left | 10000 |
| P1 L60 | 20W | 390 × 775 | Rear left | 10000 |
| P1 S Pro | 20W | 380 × 350 | Front left | 10000 |
| P3 | 24W diode, 2W infrared (1064 nm) | 400 × 400 | Front left | 6000 |
| P3 | 48W diode | 400 × 390 | Front left | 6000 |
| X1 | 120W | 800 × 800 | Front left | 6000 |
| X1 Plus | 120W | 1250 × 1250 | Front left | 6000 |
| X1 Ultra | 120W | 1250 × 2450 | Front left | 6000 |

## Model differences

- The [current S1 comparison](https://acmerlaser.com/products/portable-laser-engraver-mini-machine)
  includes 6W alongside the two heads in the
  [older manual](https://drive.google.com/file/d/1owTeh_uJkgfUMpDTB3CmTOk8lb7etuHU/view).
  The [S1 setup guide](https://acmerlaser.com/blogs/users-guidance/acmer-s1-beginners-quick-start-guide)
  confirms the common travel and lower-left origin.
- The [K1 specifications](https://acmerlaser.com/products/acmer-k1-enclosed-portable-laser-engraver)
  give the head options, area and speed. The
  [K1 manual](https://manuals.plus/m/61b143d2c70db377f6502bf00ba96ac3b9ba474be80ceac71a2947f47921c67f)
  places zero at the lower left.
- The [original P1 setup guide](https://drive.google.com/file/d/19KMmr51HAlTWslKghUjyGafR1uwKPksD/view)
  (pages 7, 9 and 10) gives a rear-left origin and USB settings.
  The [L60 comparison](https://acmerlaser.com/products/l60-engraving-area-expansion-kit)
  gives stock and extended travel by head. Use the smaller 390 mm width for
  20W where the [P1 manual](https://manuals.plus/m/ba5fe40d054874b924ac7a53164b4d009843597da51d654f86170e21c64c9a14)
  lists 400. The [P1 S Pro 20W](https://acmerlaser.com/products/acmer-p1-s-pro-laser-engraving-machine)
  has its own travel and uses the S Pro family's front-left setup.
- The [P3 model comparison](https://acmerlaser.com/products/acmer-p3-48w-diode-enclosed-laser-engraver)
  distinguishes single heads. The [P3 manual](https://drive.google.com/file/d/1Z29iYXMUjIBdYMIBAmgNmXaEszf9EU0G/view)
  (pages 5, 31 and 33) supplies controller settings. Select the installed
  source. These profiles send no switching commands.
- The [X1 series](https://acmerlaser.com/products/acmer-x1-120w-adjustable-diode-laser-engraver-cutter-water-cooled-800x800mm-large-working-area)
  [factory profiles](https://drive.google.com/drive/folders/1X1oduvG32DK6oEjFSdiIW-DUkK4ue1GI)
  specify GRBL, unmirrored axes and the three frame sizes. Plus inherits the
  USB rate and scale from X1 and Ultra where omitted. CNC and IR options are
  outside this scope.

## Connection and checks

Use buffered USB at 115200 baud and S1000 per the
[ACMER FAQ](https://acmerlaser.com/pages/faq) and
[setup downloads](https://acmerlaser.com/pages/download). Check controller
travel, origin, `$30` and `$32=1`. The P3 and X1 limits are conservative
starting values. All use dynamic power (M4) with homing and automatic air
assist off. No job scripts, repeated S words or G0 overscan are added.

Software tests exercise preview, application, placement, vector and raster
output (S250 at 25%), M5 and preservation of a connected controller's
power scale. USB operation and motion on each frame still need
[owner verification](../machine-presets.md).
