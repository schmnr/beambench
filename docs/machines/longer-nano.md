# Longer Nano 6W, Nano Pro 12W and Nano Duo presets

- Evidence level: Documentation-based. Nano 6W and Nano Pro 12W are part of
  Beta; Nano Duo remains labelled Experimental because its infrared laser
  selection is inferred. The project has never run these presets on a physical
  machine.
- Sources checked: December 9, 2026.
- Scope: stock Nano 6W and Nano Pro 12W over USB serial, base 100 × 100 mm
  field, no accessories. Stock Nano Duo over USB serial, base 160 × 140 mm
  field, no accessories, with one preset for each laser source.
- The Nano Duo's laser selection rests on an inference. See
  [Nano Duo](#nano-duo) below before using either Duo preset.

## Models and defaults

| Model | Preset ID, version 1 | Workspace X × Y | Baud | Power | Job header |
| --- | --- | --- | --- | --- | --- |
| Nano 6W | `longer_nano_6w` | 100 × 100 mm | 921600 | S1000, M3 constant power | `$nano/work/mode=1` |
| Nano Pro 12W | `longer_nano_pro_12w` | 100 × 100 mm | 921600 | S1000, M3 constant power | `$nano/work/mode=1` |
| Nano Duo, 450 nm blue | `longer_nano_duo_450nm` | 160 × 140 mm | 921600 | S1000, M3 constant power | `$nano/work/mode=1` then `$nano/laser/type=blue` |
| Nano Duo, 1064 nm infrared | `longer_nano_duo_1064nm` | 160 × 140 mm | 921600 | S1000, M3 constant power | `$nano/work/mode=1` then `$nano/laser/type=red` |

All four use the existing GRBL adapter, front-left/bottom-left origin, buffered
transfer, no homing, no air commands, no footer, no per-move S requirement and
no G0 overscan. A valid connected controller `$30` takes precedence over the
preset power scale. The profile speeds are the manufacturer's rated maximums:
300000 mm/min (5000 mm/s) for the Nano and Nano Pro, 600000 mm/min
(10000 mm/s) for the Nano Duo. They are upper limits, not material
recommendations.

## Manufacturer evidence

The Nano machines steer the beam with mirrors instead of moving a head, but
the manufacturer documents them as a GRBL-style controller on a CH340 USB
serial port. The same guide is published for the
[Nano 6W](https://wiki.longer3d.com/en/nano-6w) and the
[Nano Pro](https://wiki.longer3d.com/en/nano-pro). Sections 1.2.2, 1.2.3 and
4.1 document:

- a 100 × 100 mm working range, with the centre at X50 Y50;
- S-value max 1000 and constant power (M3);
- a required switch to engraving mode before every engraving session.
  Without it the beam is not focused;
- raster line intervals of 0.06 mm or 0.09 mm only;
- the picture plus overscan must stay inside 100 mm;
- focus distance from the bottom of the laser unit: 110 mm on the Nano and
  151 mm on the Nano Pro.

The manufacturer's shared
[device configuration for the Nano and Nano Pro](https://drive.google.com/file/d/1MqmlBzYwbHVQrcXw7gOmiVXIiwwK1yFZ/view)
specifies 921600 baud, a 100 × 100 mm field, S scale 1000, no startup homing,
buffered transfer, empty start and end commands, and these console commands:

| Purpose | Command |
| --- | --- |
| Engraving mode | `$nano/work/mode=1` |
| Rotary accessory | `$nano/work/workpiece=<diameter in mm>` then `$nano/work/mode=3` |
| Slide extension | `$nano/work/mode=4` |

Only these facts are used. The configuration itself is not copied into Beam
Bench or sent to a controller.

### Baud rate discrepancy

The guide's text prints the baud rate as "961200". The manufacturer's device
configuration and its
[USB connection article](https://www.longer.net/blogs/software/how-to-connect-the-machine-via-usb-in-different-software)
both specify **921600**. The presets use 921600. Beam Bench also tries its
other GRBL rates if the configured one gets no answer.

## How Beam Bench uses this

- Each job starts with `$nano/work/mode=1`, sent after the standard `G90`,
  `G21`, `M5` preamble and before any laser output. A Nano Duo job then
  sends its laser selection. Framing from the app sends the same lines.
  Frame with the laser on at low power: a machine with no moving head shows
  nothing when the laser is off. On the Nano Duo's infrared source, framing
  shows nothing either way, because that beam is invisible.
- Jobs use `M3`. Homing commands are never sent.
- Connection uses a status query and does not depend on the controller's
  startup text.
- Beam Bench does not restrict the line interval. Set 0.06 mm or 0.09 mm in
  the layer, and keep overscan inside the work area.

## Not covered

- Slide extension and rotary accessory. Their mode commands are listed above
  for reference. Beam Bench does not send them, and the generic rotary
  workflow has not been matched to this firmware.
- The Nano Duo's dual-axis extension, conveyor and rotary accessory, and its
  laser delay setting.
- Wi-Fi connection, offline SD card jobs, the touch screen, the focus aid and
  the bounds preview built into the machine.
- Other firmware revisions and replacement laser modules.

## Nano Duo

The Nano Duo has two laser sources: a 20 W 450 nm blue diode and a 2 W
1064 nm infrared laser. The manufacturer documents it as the same kind of
controller as the Nano: CH340 USB serial at 921600 baud, S-value max 1000,
constant power, a 160 × 140 mm field with the zero point at the lower left,
and a required switch to galvo engraving mode before work. See its
[support page](https://www.longer.net/pages/longer-nano-duo-laser-engraver),
user manual sections E and F, and FAQ. The manufacturer suggests a 0.05 mm
line interval.

### Laser selection

The manufacturer's documents name the two selection commands ("BL 450nm" and
"IR 1064nm") and say to use one after switching to galvo engraving mode, but
never print their text. The text comes from the main-board firmware the
manufacturer publishes on the same support page (version 0.1.22). Its
built-in help lists:

| Purpose | Setting | Values |
| --- | --- | --- |
| Change laser mode | `$nano/laser/type` | `red`, `blue` |
| Work mode | `$nano/work/mode` | `1` is galvo engraving |

Only these facts are used. The firmware itself is not copied into Beam Bench.

**What is an inference.** The firmware never states that `red` is the
1064 nm infrared source. It is the only other source in the machine, and the
firmware has a separate infrared power setting, so the mapping is very
likely. It has not been confirmed on a machine.

Because of that:

- Each preset sends its own selection at the start of every job, so a job
  never depends on what was selected before.
- Both presets tell the user to wear eye protection rated for 450 nm and
  1064 nm.
- The infrared preset states that the beam is invisible.

A Nano Duo owner can settle this with a
[test report](../machine-presets.md#owner-validation) that says which laser
fired with each preset.

### Not used

The manufacturer's instructions for one G-code sender add `M98` at the start
of a job and `M99` at the end, without saying what they do. The device
configuration the manufacturer publishes for the Nano has empty start and
end commands, and these presets follow that. If a Nano Duo needs those two
lines, add them under **Start G-code** and **End G-code** in the machine
profile and report it.

## Validation

Backend tests apply every preset, synchronize the project's workspace and run
a rectangle through the real planner and GRBL emitter. They check 921600 baud,
the workspace size, the engraving-mode line before any laser output, `M3`
with S250 at 25 %, no `M4`, and no homing or air commands. For the Nano Duo
they also check that the laser selection follows the engraving-mode line,
comes before any laser output, and that the other source's command never
appears. A connected-controller test preserves `$30=255` through preview and
apply. Catalog checks validate unique IDs and settings. UI tests preview and
apply every entry with confirmation. Guidance is localized in all 23 supported languages, with the Experimental label
kept on the Nano Duo entries.

No physical machine was connected or operated. Connect and reconnect,
framing, vector and raster output, pause and resume, and cancel all need
[owner validation](../machine-presets.md#owner-validation).
