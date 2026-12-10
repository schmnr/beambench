# Longer Nano 6W and Nano Pro 12W presets (Experimental)

- Evidence level: Documentation-based and labelled Experimental. The project
  has never run these presets on a physical machine.
- Sources checked: December 9, 2026.
- Scope: stock Nano 6W and Nano Pro 12W over USB serial, base 100 × 100 mm
  field, no accessories.
- The Nano Duo is **not** included. See [Nano Duo](#nano-duo) below.

## Models and defaults

| Model | Preset ID, version 1 | Workspace X × Y | Baud | Power | Job header |
| --- | --- | --- | --- | --- | --- |
| Nano 6W | `longer_nano_6w` | 100 × 100 mm | 921600 | S1000, M3 constant power | `$nano/work/mode=1` |
| Nano Pro 12W | `longer_nano_pro_12w` | 100 × 100 mm | 921600 | S1000, M3 constant power | `$nano/work/mode=1` |

Both use the existing GRBL adapter, front-left/bottom-left origin, buffered
transfer, no homing, no air commands, no footer, no per-move S requirement and
no G0 overscan. A valid connected controller `$30` takes precedence over the
preset power scale. The 300000 mm/min profile speed is the manufacturer's
rated maximum of 5000 mm/s. It is an upper limit, not a material
recommendation.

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
  `G21`, `M5` preamble and before any laser output. Framing from the app
  sends it too. Frame with the laser on at low power: a machine with no
  moving head shows nothing when the laser is off.
- Jobs use `M3`. Homing commands are never sent.
- Connection uses a status query and does not depend on the controller's
  startup text.
- Beam Bench does not restrict the line interval. Set 0.06 mm or 0.09 mm in
  the layer, and keep overscan inside the work area.

## Not covered

- Slide extension and rotary accessory. Their mode commands are listed above
  for reference. Beam Bench does not send them, and the generic rotary
  workflow has not been matched to this firmware.
- Wi-Fi connection, offline SD card jobs, the touch screen, the focus aid and
  the bounds preview built into the machine.
- Other firmware revisions and replacement laser modules.

## Nano Duo

The manufacturer documents the Nano Duo (20 W 450 nm diode and 2 W 1064 nm
infrared) as the same kind of controller: CH340 USB serial at 921600 baud,
S-value max 1000, constant power, a 160 × 140 mm field with the zero point at
the lower left, and a required switch to galvo engraving mode before work.
See its [support page](https://www.longer.net/pages/longer-nano-duo-laser-engraver),
user manual sections E and F, and FAQ.

No Nano Duo preset is added. The commands that select the blue or the
infrared source are only named in the documentation ("BL 450nm" and
"IR 1064nm"), never printed, and the infrared beam is invisible. Beam Bench
will not guess which source fires. A Nano Duo owner can unblock this by
sending the exact text of those two commands and of "Galvo Engraving Mode"
through **Request a machine preset**.

## Validation

Backend tests apply both presets, synchronize the project's workspace and run
a rectangle through the real planner and GRBL emitter. They check 921600 baud,
the 100 × 100 mm workspace, the engraving-mode line before any laser output,
`M3` with S250 at 25 %, no `M4`, and no homing or air commands. A
connected-controller test preserves `$30=255` through preview and apply.
Catalog checks validate unique IDs and settings. UI tests preview and apply
both entries with confirmation. Guidance is localized in all 23 supported
languages, with the Experimental label kept in each.

No physical machine was connected or operated. Connect and reconnect,
framing, vector and raster output, pause and resume, and cancel all need
[owner validation](../machine-presets.md#owner-validation).
