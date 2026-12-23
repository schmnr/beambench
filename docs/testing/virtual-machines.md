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
- `target/virtual-machines/paths.html` compares the controller and exporter XY paths. Use the developer window to inspect individual commands, accessories and timing.

The command exits unsuccessfully for failed or untested rows, incomplete
output or an empty run. Review unsupported rows separately. The Rust
workspace tests also check the expected catalog coverage.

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
| Ruida | Decoded RD commands, with nominal feed and channel-one power. |
| Lihuiyu M2 and M3 Nano | Virtual USB transfer and EGV replay. Enabled marking represents panel-set power. |
| JCZ LMC | USB list commands executed by a virtual board. |
| BSL | Logical marking lists before lens correction. No factory files or native staging. BSL marking requires fiber or diode output. |
| TopWisdom, Trocen and HPGL | Offline file command replay. HPGL pen-down does not measure optical power. |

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

- **Passed** means the output satisfied the checks for that job.
- **Failed** means an expected job could not be compiled or replayed, or a
  check such as bed bounds, marking length or modulation failed.
- **Unsupported** identifies a known limitation of the adapter or profile.
- **Untested** identifies missing results, including cancelled batches.
