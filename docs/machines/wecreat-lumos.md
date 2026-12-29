# WeCreat Lumos presets

- The 50 W fiber head has Beta Wi-Fi job transfer. USB and all other workflows remain Experimental. The project
  has never run these presets on a physical machine.
- Sources checked: December 10, 2026. Flex and Fiber 50W: December 25, 2026.
- Scope: the original Lumos (10 W blue diode and 3 W infrared), the Lumos Flex
  (15 W blue diode and 15 W fiber) and the Lumos with the 50 W fiber module
  or its replacement 10 W diode head. All have presets for
  USB serial with a 116 × 116 mm field and no accessories. The last two
  also support local Wi-Fi file transfer. The Lumos Ultra is not covered.
- Read [Known limits](#known-limits) before using any preset. This
  controller departs from standard GRBL in ways that matter.

## Models and defaults

| Model | Preset ID | Workspace X × Y | Baud | Power | Laser selection |
| --- | --- | --- | --- | --- | --- |
| Lumos, 455 nm Blue + 1064 nm IR (unified) | `wecreat_lumos` | 116 × 116 mm | 1000000 | S1000 | Per-layer `M18S1` (455 nm) / `M18S0` (1064 nm); framing uses visible `455 nm` |
| Lumos, 455 nm blue (legacy) | `wecreat_lumos_455nm` | 116 × 116 mm | 1000000 | S1000 | `M18S1` |
| Lumos, 1064 nm infrared (legacy) | `wecreat_lumos_1064nm` | 116 × 116 mm | 1000000 | S1000 | `M18S0` |
| Lumos Flex, 455 nm Blue + 1064 nm Fiber | `wecreat_lumos_flex` | 116 × 116 mm | 1000000 | S1000 | Per-layer `M18S1` (455 nm) / `M18S0` (1064 nm); framing uses visible `455 nm` |
| Lumos replacement 10 W diode | `wecreat_lumos_diode_10w` | 116 × 116 mm | 1000000 | S1000 | `M18S1` |
| Lumos Fiber 50W | `wecreat_lumos_fiber_50w` | 116 × 116 mm | 1000000 | S1000 | `M18S0` |

Over USB all of them use the existing GRBL adapter, rear-left/top-left origin, no homing, no
air commands and no footer. Jobs are sent one line at a time, each line
waiting for its acknowledgement. The profile speed is the manufacturer's rated
maximum: 240000 mm/min (4000 mm/s) for the Lumos, 600000 mm/min (10000 mm/s)
for the Flex and 900000 mm/min (15000 mm/s) for the Fiber 50W. It is an upper
limit, not a material recommendation.

An original Lumos job starts with the manufacturer's own start commands, then the laser
selection:

```
M15S1
M16
M57A130B120
M107X-60Y-60
M19S0
M18S1 or M18S0
```

The Flex and the Fiber 50W have longer start commands of their own, also from
the manufacturer's device settings. Two things differ from those settings:

- The Fiber 50W's settings turn the laser on at full power (`M3S1000`) before
  the first move. Beam Bench leaves that out. Every job sets its own power.
- The Fiber 50W sends `M38F48`, a 48 kHz pulse rate. It is the only rate seen in
  the manufacturer's settings and Beam Bench has no control for it.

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
- An owner found that a frame sent without its own power burned at the power the
  last job left behind. Beam Bench writes the power, zero by default, in every
  frame.
- The stock Fiber 50W and replacement 10 W diode profiles select
  outline mode (M1S1, M3) and raster mode (M1S0, M4) after M5.
  The 48 kHz command applies only to the fiber head. Verify mixed jobs
  on the machine. These mode changes do not apply to custom headers.
- No cover interlock is documented. Treat the machine as open: all presets
  tell the user to wear eye protection rated for 455 nm and 1064 nm, and the
  infrared preset says the beam is invisible.

## Local Wi-Fi file transfer

### Sending a job

Wi-Fi job transfer is **Beta for the 50 W fiber head** and **Experimental
for the replacement 10 W diode**. The laser cannot confirm which head is
installed. Check the head, focus, enclosure, material and protective
eyewear before sending. Use a trusted local network. HTTP and FTP traffic
is unencrypted.

1. Disconnect the serial session and select the matching stock preset.
   Use Absolute Coordinates on a flat 116 × 116 mm bed with no rotary,
   scanning offsets, custom commands or Z motion.
2. Open **Lumos Wi-Fi** in the desktop Laser panel. Enter the laser's
   private IPv4 address and choose **Send job file**. Review the head,
   address and machine coordinates. Beam Bench checks the job header,
   head selection and frequency commands against the stock preset.
   Confirm that the physical head matches. Sending replaces the pending file.
3. Beam Bench checks device identity and idle state before and after
   upload, then submits the file checksum. If receipt is uncertain,
   **do not start the file**. Check and clear the pending job at the
   laser before retrying.
4. Verify the job at the machine and press its physical start button.
   Closing the monitor or quitting Beam Bench leaves the file on the laser.

### Experimental framing and controls

**Frame bounds** on the 50 W head sends a separate pointer preview.
Confirming starts the preview immediately. Every move requests zero marking
power. Stay at the laser and use **Stop** to end preview. There is no
Wi-Fi framing for the replacement diode.

The monitor distinguishes waiting for the button, running, paused and
finished. A return to idle alone cannot confirm completion. Pause and Stop
require a matching live state. Resume requires a confirmed upload and a
previously observed run. A pending file cannot be cancelled over Wi-Fi.
The monitor follows the uploaded file even if you change documents.
The controller reports no job identifier. Do not operate the same laser
from other software during monitoring.

Framing and software controls require a stable device identifier.
If the ID is missing, use the controls on the laser. On a lost connection
or an unconfirmed command, check the laser immediately and use its physical
stop if necessary. Never rely on a network command for emergency stopping.
Close the monitor only after checking the machine.

## Not covered

- Rotary and slide accessories, the camera and focus aids.
- The Lumos Ultra. Its field is 210 × 210 mm, its two lasers need different
  lenses fitted by hand, and its fiber laser needs pulse settings these presets
  do not send. It gives the same name as the Lumos when it connects, so check
  the model before choosing a preset.
- Wi-Fi on the original dual-source Lumos and Flex.

## Reporting

If a job stops early, loses lines or engraves with the wrong laser, use
**Help > Report a Bug...** and name the machine. The report carries the
commands sent and the controller's replies.
