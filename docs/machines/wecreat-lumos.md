# WeCreat Lumos presets (Experimental)

- Evidence level: Documentation-based and labelled Experimental. The project
  has never run these presets on a physical machine.
- Sources checked: December 10, 2026.
- Scope: the original Lumos (10 W blue diode and 3 W infrared) over USB
  serial, 116 × 116 mm field, no accessories, with dual-source and single-source
  presets. The Lumos Ultra, Flex and fiber models are not covered.
- Read [Known limits](#known-limits) before using any preset. This
  controller departs from standard GRBL in ways that matter.

## Models and defaults

| Model | Preset ID, version 1 | Workspace X × Y | Baud | Power | Laser selection |
| --- | --- | --- | --- | --- | --- |
| Lumos, 455 nm Blue + 1064 nm IR (unified) | `wecreat_lumos` | 116 × 116 mm | 1000000 | S1000 | Per-layer `M18S1` (455 nm) / `M18S0` (1064 nm); framing uses visible `455 nm` |
| Lumos, 455 nm blue (legacy) | `wecreat_lumos_455nm` | 116 × 116 mm | 1000000 | S1000 | `M18S1` |
| Lumos, 1064 nm infrared (legacy) | `wecreat_lumos_1064nm` | 116 × 116 mm | 1000000 | S1000 | `M18S0` |

All three use the existing GRBL adapter, rear-left/top-left origin, no homing, no
air commands and no footer. Jobs are sent one line at a time, each line
waiting for its acknowledgement. The profile speed is the manufacturer's rated
maximum, 240000 mm/min (4000 mm/s). It is an upper limit, not a material
recommendation.

Every job starts with the manufacturer's own start commands, then the laser
selection:

```
M15S1
M16
M57A130B120
M107X-60Y-60
M19S0
M18S1 or M18S0
```

## Manufacturer evidence

The manufacturer's
[device configuration](https://cdn.shopify.com/s/files/1/0734/9773/9561/files/WeCreat-Lumos-v1.5.lbdev?v=1754041991)
specifies a serial G-code device at 1000000 baud, a 116 × 116 mm field with
the Y axis mirrored (origin at the rear left), S scale 1000, no startup
homing, the start commands above, no end commands, and these console commands:

| Purpose, as labelled | Command |
| --- | --- |
| "455Blue" | `M18S1` |
| "1064red" | `M18S0` |
| "svg" | `M1S1` |
| "BMP" | `M1S0` |

Only these facts are used. The configuration itself is not copied into Beam
Bench or sent to a controller. The manufacturer does not publish what
`M16`, `M19`, `M57` and `M107` do. Beam Bench sends them because the
manufacturer's configuration sends them before every job.

The manufacturer states 10 W for the diode, 3 W for the infrared laser and a
4000 mm/s maximum speed. The wavelengths come from the command labels.

## Known limits

These come from one owner's published measurements on the related Lumos
Ultra, which identifies itself with the same controller name. None has been
checked on an original Lumos.

- The controller answers a status query with `Idle` even while a job runs.
  Beam Bench cannot tell from it when the machine has finished, so a job may
  be shown as complete while the last lines are still being engraved.
- Settings queries such as `$$` return no values. Beam Bench uses the preset's
  S1000 scale.
- Sending many lines ahead lost moves on the Ultra. That is why these presets
  send one line at a time. It is slower. Whether it is reliable on long jobs
  is not known.
- `M8` is rejected, so the presets send no air commands.
- The laser selection is forgotten after a controller reset. The presets send
  it again for each job and frame. The unified preset selects per layer.
- `M1S1` and `M1S0` ("svg" and "BMP") are not sent. What they change, and
  which one is active after power-on, is not documented.
- No cover interlock is documented. Treat the machine as open: all presets
  tell the user to wear eye protection rated for 455 nm and 1064 nm, and the
  infrared preset says the beam is invisible.

## Not covered

- Rotary and slide accessories, the camera, focus aids and the machine's
  network interface.
- Lumos Ultra, Lumos Flex and Lumos fiber models. They have different sources
  and need pulse settings these presets do not send.

## Reporting

If a job stops early, loses lines or engraves with the wrong laser, use
**Help > Report a Bug...** and name the machine. The report carries the
commands sent and the controller's replies.
