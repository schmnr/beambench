# Virtual Machine Test Center

This internal developer tool runs from a source checkout. The shipped app and CLI have no Test Center entry points.

## Automated verification

Run the same offline check as CI from the repository root.

```sh
npm --prefix tauri-app run test:machines
```

Rust compiles the seven fixtures for every bundled target. The desktop
simulator replays every successful trace and checks final position and
power. For controllers and presets with working vector output it also
exercises applicable controls and nine fault scenarios. It uses no saved
profiles, live transports, downloaded catalogs or local API.

- `target/virtual-machines/report.json` lists the status, motion counts, duration, trace source, warnings and fault results.
- `target/virtual-machines/paths.html` groups unsupported cases by driver and job and compares the controller and exporter XY paths. Use the developer window to inspect individual commands, accessories and timing.

For each unsupported combination in the bundled catalog, the runner also
checks the driver’s rotary capability or exercises the output code. The
checks distinguish a rejected operation, pauses without power in replay,
a complete on/off raster with a conversion warning, and focus changes
that require a simulated lift. See each row’s
`limitation_check` and the totals in `summary.limitation_checks`. Unexpected
success or a different failure needs investigation. A simulated lift does
not establish that a stock machine can change focus between passes. The Z
control in the simulator covers manual jogging separately.

The command exits unsuccessfully for failed or untested rows, incomplete
output or an empty run. Review unsupported rows separately. The Rust
workspace tests also check the expected catalog coverage.

A controller backed by a stock preset counts once. Its `preset_id` and
`preset_name` identify that preset. Both the controller and preset IDs
resolve to the same target, including the eight xTool V2 models. Saved
profiles remain separate. Bundled LaserPecker LX, LP and Slide presets
use the named adapter, including those stored with GRBL firmware.

## Investigate a failure

For an interactive debug session, install the desktop dependencies and run

```sh
cd tauri-app
VITE_BEAMBENCH_TEST_CENTER=1 npm run tauri -- dev --features test-center
```

On PowerShell, set `$env:VITE_BEAMBENCH_TEST_CENTER = '1'` before running
`npm run tauri -- dev --features test-center`.

Open **Help → Virtual Machine Test Center**. All controls in this window
operate on a simulation. A virtual stop has no effect on a connected laser.

## Replay a job

1. Choose a controller, a machine preset, a saved profile or a file exporter.
   Select a test job or **Current project**. The latter replans a copy of
   the enabled layers against the virtual bed. It does not use live head
   coordinates, selection-only output or session alignment.
2. Connect the virtual controller. Where available, jog, set a virtual
   origin, home or frame the marking area. File exporters only have playback.
3. Start the job. Inspect the highlighted move, coordinates, power, duration
   and command. The drawing uses the controller trace independently of the
   normal project preview. Speed and power overrides affect simulation only.
4. Pause or stop playback to inspect individual steps. Try the focus and
   rotary jobs to see axis movement. Those jobs add virtual accessories and
   do not establish which accessories are installed on a machine.
5. Inject a fault immediately or schedule it at a numbered move. Try a
   dropped connection, missing acknowledgment, controller reset, open door,
   stuck emergency stop, corrupt reply, missing laser-off confirmation or
   shutdown during a mark. A question mark for power means output could not
   be confirmed off. Reset the simulation to clear a latched fault.

Controls, interlocks, transport faults and timing are software models.
They do not test a physical door switch, pedal, laser shutdown, network or
USB connection. Do the [release smoke checks](release-smoke-record.md)
separately. A job can pass here and still require setup or be unavailable
for live output. See [controller compatibility](../controller-compatibility.md).

## What the trace measures

| Target | Trace source and limits |
| --- | --- |
| GRBL family, LaserPecker, Marlin, Snapmaker and Smoothieware | Replayed emitted G-code. Some vendor setup commands are treated as opaque and noted in the trace. Unknown commands can prevent replay. |
| xTool D1, D1 Pro and M1 | Native compiler G-code, including D1 coordinate resets and M1 focus moves. |
| xTool P2, P2S, P3 and Aliencell Wi-Fi | Decoded XY motion from packed BGCode or the .al archive, verified against compiler instructions. Setup and park sequences are excluded. |
| xTool F-series and X1 | Checks the motion in XF or ZIP files against compiler instructions. Display uses encoder coordinates before device compensation and autofocus. |
| Ruida | Decoded RD commands with nominal feed and channel-one power. Focus replay checks separate files, table positions, beam-off moves and the final return on a virtual lift. Rotary replay verifies settings, a laser-off test turn and RD upload on a virtual controller. |
| Lihuiyu M2 and M3 Nano | Virtual USB transfer and EGV replay. Enabled marking represents panel-set power. |
| JCZ LMC | USB list commands executed by a virtual board, including timed point exposures. |
| BSL | Logical marking lists before lens correction. No factory files or native staging. BSL marking requires fiber or diode output. |
| TopWisdom, Trocen and HPGL | Offline file command replay. HPGL pen-down does not measure optical power. |

The Trocen dot and grayscale checks replay motion blocks based on
LaserCAD 8.19.2 offline exports. For dots, the planner determines where
to mark. The replay checks an unpowered move followed by a stationary
exposure at each point. For horizontal grayscale scans it checks the
shade at each change in tone, reversing the traversal on return rows.
The display estimates power by interpolating between the layer limits.
These checks omit the UD5 file header and panel preview. The regular
file exporter still declines both operations.

The rotary fixture uses a chuck with a 100 mm circumference. D1 and D1 Pro
apply the signed multiplier in the native M102 command. LaserPecker LX1,
LP2 Plus and the three LP4 profiles use scaled Y moves and their own rotary
start and exit commands. The simulator checks the mode changes with power
off and reports the angle from the starting position. Slide models and
LX1 Max use different profiles.

For vector passes on F2 Ultra and F2 Ultra UV the simulator checks relative
focus moves in the XF file. The fixture assumes 12 mm of clearance. For P3
it reads the lifting platform position in the packed job, with a stationary
lens during marking. The displayed Z is the change in focus relative to
the work surface. Both checks require the original height to be restored.
These are offline simulations. The connected drivers still reject these
rotary and per-pass focus jobs.

The Aliencell X1 accessory checks replay vector motion only. For the
Y chuck, XY shows the unwrapped surface and A shows the workpiece angle.
The X1 commands three times this angle. The focus check models each pass
as a separate outline. Lowering focus by 0.5 mm appears as Z −0.5 mm in
the simulator and a positive depth change in the file. Both behaviors
were compared with Aliencell Space 1.8.7 virtual X1 exports. Setup,
Wi-Fi start parameters and lift timing are outside the replay. These
checks do not establish support on the X1 Lite or E1.

Ruida rotary jobs use Current Position. The rotary fixture uses a virtual
Y-axis chuck. A saved profile can also exercise the U port or a roller.
A estimates shaft angle from decoded Y travel, steps per turn and the
read-back chuck object or roller diameter. Reverse changes the test turn
only. Actual gearing, wiring, slip and mark direction require physical checks.

Durations use commanded speeds and modeled delays. Acceleration, controller
scheduling and travel time can differ. Each trace is limited to 200,000 moves. The simulator also checks
for more than 200,000 input points or raster runs before encoding.

## Check a release

In **Release matrix**, run the suite and filter results by outcome. The
desktop checks the available catalog and saved profiles. It also runs
nine fault scenarios at the first powered move of the vector job on each
virtual controller. Save the JSON report to keep the results. Review saved
machine names, IDs and diagnostic text before sharing the report.

The jobs cover two vector powers, repeated passes near an edge, a binary
raster with overscan, a grayscale ramp, powered dots, focus stepping and
rotation. Each row identifies the target and job, with a trace source,
motion count, duration in milliseconds and diagnostic detail where available.

- **Standard pass** counts a successful vector, passes, raster, grayscale
  or dot job under `standard_passed`.
- **Accessory pass** counts a successful focus or rotary job under
  `synthetic_passed`. These fixtures inject a virtual accessory even when
  the stock machine has no such axis. Both kinds of pass have status
  `passed`, with scope `standard` or `synthetic_accessory` respectively.
- **Failed** means an expected job could not be compiled or replayed, or a
  check such as bed bounds, marking length or modulation failed.
- **Unsupported** includes a reason. Use the reason filters to separate
  the cases below. An unexpected compiler or replay rejection of a bundled
  job still fails the check.
- **Untested** identifies missing results, including cancelled batches.

| Reason | Meaning |
| --- | --- |
| `hardware_limit` | The stock hardware lacks a required capability, such as powered Z on a D1. |
| `mode_restriction` | The selected mode or export format excludes this operation. |
| `driver_unsupported` | The planner or adapter lacks the required output. |
| `simulator_gap` | The simulator cannot replay an instruction, such as a saved profile's custom command. |
| `unverified` | Evidence is missing for the exact operation, such as Z steps between passes on a stock LaserPecker profile. |
