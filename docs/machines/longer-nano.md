# Longer Nano 6W, Nano Pro 12W and Nano Duo presets

Nano 6W and Nano Pro 12W are Beta. Both Nano Duo presets remain Experimental.
The commands match the device profile, but physical source selection and job
completion have yet to be verified with Beam Bench.

These presets cover stock machines on USB serial without accessories.
For the Nano Duo, choose the preset for the intended wavelength and
[check the source settings](#laser-selection) before using it.

## Models and defaults

| Model | Preset ID | Workspace X × Y | Baud | Power | Job header |
| --- | --- | --- | --- | --- | --- |
| Nano 6W | `longer_nano_6w` | 100 × 100 mm | 921600 | S1000, M3 constant power | `$nano/work/mode=1` |
| Nano Pro 12W | `longer_nano_pro_12w` | 100 × 100 mm | 921600 | S1000, M3 constant power | `$nano/work/mode=1` |
| Nano Duo, 450 nm blue | `longer_nano_duo_450nm` | 160 × 140 mm | 921600 | S1000, M3 constant power | `$nano/work/mode=1` then `M98` then `T0M6` |
| Nano Duo, 1064 nm infrared | `longer_nano_duo_1064nm` | 160 × 140 mm | 921600 | S1000, M3 constant power | `$nano/work/mode=1` then `M98` then `T1M6` |

All four use the existing GRBL adapter, front-left/bottom-left origin, buffered
transfer, no homing, no air commands, no custom footer, no per-move S requirement and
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
  sends `M98` and selects the laser. Normal framing selects the same laser
  without `M98` or `M99`. An explicit laser-off frame can omit the profile
  commands. A galvo has no visible head motion and the 1064 nm beam is
  invisible. A blank frame does not establish that the laser is off.
- Jobs use `M3`. Homing commands are never sent.
- Connection uses a status query and does not depend on the controller's
  startup text.
- Beam Bench does not restrict the line interval. For the Nano and Nano
  Pro, set 0.06 mm or 0.09 mm in the layer. Keep overscan inside the work
  area on all three models.

## Not covered

- Slide extension and rotary accessory. Their mode commands are listed above
  for reference. Beam Bench does not send them, and the generic rotary
  workflow has not been matched to this firmware.
- The Nano Duo's dual-axis extension, conveyor and rotary accessory, and manual
  adjustment of the laser switch delay.
- Wi-Fi connection, offline SD card jobs, the touch screen, the focus aid and
  the bounds preview built into the machine.
- Other firmware revisions and replacement laser modules.

## Nano Duo

The Nano Duo has two laser sources: a 20 W 450 nm blue diode and a 2 W
1064 nm infrared laser. The manufacturer documents it as the same kind of
controller as the Nano: CH340 USB serial at 921600 baud, S-value max 1000,
constant power, a 160 × 140 mm field with the zero point at the lower left,
and a required switch to galvo engraving mode before work. See its
[support page](https://www.longer.net/pages/nano-duo-download),
user manual sections E and F, and FAQ. The manufacturer suggests a 0.05 mm
line interval.

### Laser selection

The [Nano Duo manual](https://drive.google.com/file/d/1RFhSbKAnwEcbwhmD1GR3vvvTJYInItqa/view)
(page 46) specifies engraving mode first, then the source, before framing
and starting a job. The Nano Duo device profile pairs the **BL 450nm**
button with `T0M6` and **IR 1064nm** with `T1M6`. Both commands also appear
in the controller (V0.1.22) and display firmware published on
[LONGER's support page](https://www.longer.net/pages/nano-duo-download).
The firmware command tables alone do not identify the wavelengths.

Check these two button assignments in the device profile supplied with your
machine. If they differ, stop and check the firmware and profile with LONGER.
Use eye protection rated for both 450 nm and 1064 nm.

Version 2 of each Duo preset sends the selected command on every job.
When streaming, Beam Bench waits for the controller to acknowledge
each step in order before sending motion or power commands. An
acknowledgement does not verify the physical wavelength.

Beam Bench updates the matching stock version 1 header in saved settings
and imported Beam Bench profiles. Custom start or end commands, additional
sources and custom dialects are preserved. Review any custom profile
separately. Previously exported G-code files keep their original commands.
The Nano 6W and Nano Pro 12W presets remain at version 1.

### Job start, finish and timing

For stock Nano Duo USB presets, Beam Bench adds job commands when it
generates the engraving file or stream. Leave the saved header and footer
as supplied. Adding custom start or end commands disables automatic job
markers.

1. With the beam off, Beam Bench sends `$nano/work/mode=1`, then `M98` to
   start the job, then `T0M6` for blue or `T1M6` for infrared.
2. All layers and passes use the selected source.
3. After the final `M5` and any finish travel, Beam Bench sends `M99` once.
   The controller waits for queued moves to finish before acknowledging it.

Page 24 of the [Nano Duo manual](https://drive.google.com/file/d/1RFhSbKAnwEcbwhmD1GR3vvvTJYInItqa/view)
lists the USB start and end commands. [LONGER's job exporter](https://www.longer.net/pages/download-software)
also places `M98` before source selection and `M99` at the end.

Cancellation uses the normal stop procedure. Beam Bench does not send
`M99` as a stop command or offer a partial restart. After an interruption,
verify the machine state and source before starting a new job.

The separate `G4D125` command sets laser switch timing for the next `M98`.
On [controller firmware V0.1.22](https://www.longer.net/pages/nano-duo-download),
125 selects the default timing. It does not pause motion for 125 ms.
Beam Bench leaves this setting alone, so any pending adjustment made
outside Beam Bench can affect the next job.

## Validation

Backend tests apply every preset, synchronize the project's workspace and run
a rectangle through the real planner and GRBL emitter. They check 921600 baud,
the workspace size, the engraving-mode line before any laser output, `M3`
with S250 at 25 %, no `M4`, and no homing or air commands. For the Nano Duo
they also check that the laser selection follows the engraving-mode line,
comes before any laser output, and that the other source's command never
appears. Streaming tests check acknowledgement order, rejection and
cancellation. Virtual jobs check the start and end sequence. A simulated
controller test preserves `$30=255` through preview and apply. Catalog checks
validate unique IDs and settings. UI tests preview and apply every entry
with confirmation. Guidance is localized in all 23 supported languages,
with the Experimental label kept on the Nano Duo entries.

No physical machine was connected or operated. Connect and reconnect,
framing, vector and raster output, pause and resume, and cancel all need
[owner validation](../machine-presets.md#owner-validation).
