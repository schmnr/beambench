# xTool F1 and F1 Ultra

## Current firmware (Beta)

Choose **xTool F1 (V2, current firmware)** for the 115 × 115 mm field or **xTool F1 Ultra (V2, current firmware)**
for the 220 × 220 mm field. Both use the [xTool V2 adapter](../controller-compatibility.md#current-compatibility).

1. In **Device Settings**, choose **Network**. A USB cable creates a network
   interface at `201.234.3.1`. For Wi-Fi, enter the machine's LAN address.
2. Use port `28900`. Click **Connect** and follow the pairing prompt on the
   machine using its physical button.
3. Check the model and field size before framing. V2 supports job upload,
   framing, autofocus, camera snapshots, pause and stop. Physical testing
   with Beam Bench is pending.

The original F1 uses its own infrared job settings. It accepts frequency
without an adjustable pulse width. If an upload is rejected, check the
machine panel and resolve the error before sending another job.

If an older profile uses port `8780`, select the V2 preset for current
firmware. Changing the port alone leaves the old G-code protocol selected.

## Legacy G-code presets (Experimental)

The rest of this guide applies only to older firmware that accepts G-code
on port `8780` over the USB network interface.

- Evidence level: Documentation-based and labelled Experimental. The project
  has never run these presets on a physical machine.
- Sources checked: December 10, 2026.
- Scope: the F1 (10 W blue diode and 2 W infrared) and the F1 Ultra (20 W blue
  diode and 20 W fiber), flat work, connected with the USB cable, with one
  preset for each laser source. The F1 Lite, F2 models and accessories are not
  covered.

### Models and defaults

| Model | Preset ID, version 1 | Field X × Y | Power | Laser selection |
| --- | --- | --- | --- | --- |
| F1, 455 nm blue | `xtool_f1_455nm` | 115 × 115 mm | S1000 | `M114S1` |
| F1, 1064 nm infrared | `xtool_f1_1064nm` | 115 × 115 mm | S1000 | `M114S2` |
| F1 Ultra, 455 nm blue | `xtool_f1_ultra_455nm` | 220 × 220 mm | S1000 | `G21` |
| F1 Ultra, 1064 nm fiber | `xtool_f1_ultra_1064nm` | 220 × 220 mm | S1000 | `G4M1000`, `G22` |

All four use the existing GRBL adapter over the network, rear-left/top-left
origin, buffered transfer, no homing and no air commands. The profile speeds
are the manufacturer's rated maximums, 240000 mm/min (4000 mm/s) for the F1
and 600000 mm/min (10000 mm/s) for the F1 Ultra. They are upper limits, not
material recommendations.

### Connecting

These machines are not serial devices. The USB cable gives the computer a
network link to the machine, and the machine takes G-code on that link.

1. Connect the machine with its USB cable and switch it on.
2. Close the manufacturer's own software. Only one program can use the link.
3. Apply one of the presets to a new device.
4. Open **Device Settings**. For a new device with one of these presets, Beam
   Bench fills in **Network**, address `201.234.3.1` and port `8780`.
5. Click **Connect**.

### Firmware

The manufacturer's
[system upgrade notice](https://support.xtool.com/article/3078) describes new
firmware that changes how software connects to the F1 and F1 Ultra. Owners
report that machines with newer firmware refuse port 8780. Use the
[V2 presets](#current-firmware-beta) for those machines.

### Manufacturer evidence

The manufacturer publishes a device configuration for each machine, linked
from its guides for the [F1](https://support.xtool.com/article/496) and the
[F1 Ultra](https://support.xtool.com/article/1377):

| Setting | F1 | F1 Ultra |
| --- | --- | --- |
| Connection | Network, `201.234.3.1`, port 8780 | The same |
| Field | 115 × 115 mm, Y mirrored | 220 × 220 mm, Y mirrored |
| Power scale | S1000 | S1000 |
| Transfer | Buffered | Buffered |
| Startup homing | Off | Off |
| Start commands | `$L`, `G90`, `G0 F240000` | `$L`, `G90`, `G0 F180000` |
| End commands | `M116A127B127`, `G90`, `M6`, `$P` | The same |

Only these facts are used. The configurations themselves are not copied into
Beam Bench. The manufacturer does not publish what `$L`, `$P`, `M6` and
`M116` do. Beam Bench sends them because the manufacturer's configuration
sends them at the start and end of every job.

#### Laser selection

- **F1.** The configuration labels `M114S1` "BLUE_LASER" and `M114S2`
  "RED_LASER", and the guide says to send `M114S2` before starting an infrared
  job. It also says the blue laser is selected again after an infrared job.
  Each preset sends its own selection first, then the start commands, the same
  order as the guide.
- **F1 Ultra.** The guide switches to the fiber laser by replacing the line
  that contains `G21` at the start of a job with two lines, `G4M1000` and
  `G22`. The fiber preset sends those two lines after the start commands. The
  blue preset sends `G21` in the same place. That `G21` is what selects the
  blue laser is inferred from that instruction, not stated.
- The fiber laser's pulse frequency stays at the machine's default, 30 kHz.
  The guide gives `G0Q` with a value from 30 to 60 to change it. Add it to the
  device's job start commands if needed.

Beam Bench also sends its standard `G90`, `G21`, `M5` before the start
commands, and `M5` after the end commands. On the F1 Ultra, whose start
commands open with `$L`, that line stays the first of the job. Framing sends the same start and
end commands.

### What is not known

- **Whether the machine answers a status query.** Beam Bench connects to a
  network G-code machine only after it answers a status query the way GRBL
  does. Nothing published shows what these machines answer. If they answer
  differently, the connection fails with a message that the controller did
  not respond as a GRBL laser, and no job can run.
- Whether the selection holds for a whole job when sent this way.
- Whether the lid check applies to jobs sent this way. Both presets tell the
  user to wear eye protection rated for 455 nm and 1064 nm, and the infrared
  presets say the beam is invisible.
- How the machine reports that a job has finished.

### Not covered

- The rotary attachment, slide extension and conveyor. The manufacturer's
  guides list extra commands for them.
- Autofocus, the camera and Wi-Fi.
- F1 Lite, F2, F2 Ultra and other models.

## Reporting

If the connection fails or a job misbehaves, use **Help > Report a Bug...**
and include the machine model, firmware version, preset name and whether
you connected by USB or Wi-Fi.
