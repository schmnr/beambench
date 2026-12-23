# Creality Falcon T1C presets

- Evidence level: Documentation-based (Beta). The project has never run these
  presets on a physical machine.
- Sources checked: December 10, 2026.
- Scope: stock Falcon T1C over USB serial, base 120 × 120 mm field, no
  accessories, with dual-source and single-source presets.
- The laser selection has not been confirmed on a machine. See
  [Laser selection](#laser-selection) before using any preset.

## Models and defaults

| Model | Preset ID, version 1 | Workspace X × Y | Baud | Power | Source selection |
| --- | --- | --- | --- | --- | --- |
| Falcon T1C, dual-source | `creality_falcon_t1c` | 120 × 120 mm | 115200 | S1000 | Per layer, visible blue for framing by default |
| Falcon T1C, 450 nm blue | `creality_falcon_t1c_450nm` | 120 × 120 mm | 115200 | S1000 | `M500 D12` |
| Falcon T1C, 1030 nm infrared | `creality_falcon_t1c_1030nm` | 120 × 120 mm | 115200 | S1000 | `M500 D11` |

All three use the existing GRBL adapter, front-left/bottom-left origin, buffered
transfer, no homing, no air commands and no footer. A valid connected
controller `$30` takes precedence over the preset power scale. The profile
speed is the manufacturer's rated maximum, 390000 mm/min (6500 mm/s). It is an
upper limit, not a material recommendation.

## Manufacturer evidence

The Falcon T1C steers the beam with mirrors instead of moving a head. It has a
15 W 450 nm blue diode and a 5.5 W 1030 nm infrared laser, combined into one
beam. The manufacturer's
[FAQ](https://wiki.creality.com/en/laser-engraver/falcon-t1c/t1c-faq) gives
the 120 × 120 mm field, 100 mm height, 6500 mm/s maximum speed, the two
sources and real-time control over a data cable. The same FAQ says the cover
stops the laser when opened and still recommends goggles.

The manufacturer's
[device configuration](https://wiki.creality.com/t1c/falcon_t1c.lbdev)
specifies a serial G-code device, a 120 × 120 mm field with the origin at the
front left, S scale 1000, no startup homing, empty start and end commands, and
these console commands:

| Purpose | Command |
| --- | --- |
| Infrared laser, labelled "RED-5.5W" | `M500 D11` |
| Blue laser, labelled "BLUE-15W" | `M500 D12` |
| Autofocus | `$hz1` |
| Z home | `$HZ` |

Only these facts are used. The configuration itself is not copied into Beam
Bench or sent to a controller. The controller identifies itself as grblHAL in
the manufacturer's connection guide.

### Baud rate

The device configuration does not state a baud rate. The presets use 115200.
Beam Bench also tries its other GRBL rates if the configured one gets no
answer.

## Laser selection

The two commands and their labels come from the manufacturer. What has not
been confirmed on a machine is that sending one at the start of a job is
enough, and that the selection holds for the whole job. Because of that:

- The dual-source preset turns output off before each source switch. Use
  `M500 D12` for blue and `M500 D11` for infrared. Framing defaults to blue.
- Single-source presets select their laser at the start of each job and frame.
- The infrared beam is invisible. Use protection rated for both wavelengths.

## Not covered

- Autofocus and Z home. Their commands are listed above for reference. Beam
  Bench does not send them: focus with the machine's own controls first.
- Air assist, the rotary roller, the extension table and the purifier.
- Wi-Fi, offline TF card jobs, the camera and flame detection.
- Other firmware revisions.

## Reporting

If a job engraves with the wrong laser, or not at all, use
**Help > Report a Bug...** and name the machine. The report carries the
commands sent and the controller's replies.
