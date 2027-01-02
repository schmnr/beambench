# Controller Compatibility

Beam Bench supports controllers by their control board and firmware, not by
the laser source. A CO2 laser may use Ruida, Lihuiyu, GRBL, or another
controller, so select the controller that is actually installed in the
machine.

`Beta` means the adapter or preset is part of normal Beam Bench beta use: it
builds on an established open protocol, vendor-documented G-code contract, or
independently corroborated wire specification and has passed Beam Bench's
software, protocol, and virtual-controller tests, while real-world owner
reports are still being collected. `Experimental` is reserved for adapters and
presets that still carry significant protocol unknowns, unverified hardware
pinouts, no job support yet, or brand-new complex transports. Experimental
choices carry the `(Experimental)` label directly in the controller selector.
The JCZ galvo driver also shows one notice to accept, once per board.

## Current Compatibility

Named machine presets supply model defaults and have their own evidence scope.
They do not change an adapter's status below. See the
[preset catalog process and evidence records](machine-presets.md). The original
[Sculpfun S9 preset](machines/sculpfun-s9.md) uses the existing GRBL adapter and
is documentation-based, with physical Beam Bench testing pending.
The [Longer RAY5 10W preset](machines/longer-ray5-10w.md) supplies documented
defaults for GRBL 1.1 over USB serial. It does not establish compatibility with
other RAY5 firmware, offline controls or accessories. The additional
[RAY5 5W/20W/40W and Laser B1 20W/30W/40W presets](machines/longer-usb-presets.md)
are also documentation-based USB configurations. RAY5 20W starts at a smaller
375 x 365 mm workspace because LONGER's published dimensions conflict. These
entries do not cover the RAY5 mini and miniS, which share an entry of their own.
The [Nano 6W and Nano Pro 12W](machines/longer-nano.md) are Beta. The
Nano Duo presets remain Experimental. See also the documented USB defaults
for [Laser Tree K1](machines/laser-tree-k1.md) and
[Snapmaker 2.0](machines/snapmaker-2.md).
The [common GRBL USB expansion](machines/common-grbl-usb-presets.md) adds exact
Ortur/Aufero, AtomStack Pro V2, standard Falcon2, Sculpfun and Two Trees
configurations, also documentation-based. These presets do not establish
brand-wide compatibility. D1/D1 Pro use separate [native USB and Wi-Fi adapters](machines/xtool-d1.md)
and stock-module presets. Physical testing is pending.
The [Ortur and Aufero USB serial catalog](machines/ortur-usb-presets.md) includes
the original Laser Master 2 and module-specific workspaces for newer models.
The [Monport GRBL K40 presets](machines/monport-usb-presets.md) cover the
300 x 200 mm K40 with GRBL controller 2.0 and K40 Pro / G320. These use
rear-left coordinates and are documentation-based, with physical testing
pending. Stock Nano, Reno DSP, fiber and UV controllers require separate
support; these entries do not establish brand-wide compatibility.


| Controller choice | Connection | Status | Current scope |
| --- | --- | --- | --- |
| GRBL | Serial | Supported | Existing GRBL job, framing, homing, jogging, unlock, origin, pause/resume, and status workflow. Experimental generic rotary mode is described below. |
| GRBL | Network (TCP) | Beta | Same GRBL controls over a raw TCP/Telnet endpoint, such as a Wi-Fi bridge. Covered by loopback tests; physical Wi-Fi controller testing is still outstanding. |
| FluidNC | Serial or Network (TCP, normally port 23) | Beta | Requires an exact FluidNC identity and uses the normal GRBL-family job and machine controls. |
| grblHAL | Serial or Network (TCP, normally port 23) | Beta | Requires exact grblHAL firmware identity and uses the normal GRBL-family job and machine controls. |
| LaserPecker LX1 / LX1 Max, LP2 Plus, LP4 / LP4 Safeguard, LP5 | Serial (460800 baud) | Beta | Explicit LaserPecker adapter with official-profile workspaces, power scales, top-left coordinates, regular-mode commands, dual-laser selection for LP4/LP5, and shared GRBL-family jobs and controls. |
| LaserPecker LX2 | Network (GRBL/TCP port 8888) | Beta | Explicit LaserPecker adapter with the official 500 x 305 mm, S0-1000 profile and required `START_PRINT` job header. |
| Longer Nano 6W, Nano Pro 12W | Serial (921600 baud) | Beta | Built-in presets on the GRBL adapter from the manufacturer's published settings: 100 x 100 mm, front-left origin, S0-1000 at constant power, and the engraving-mode command at the start of each job. Line interval must be 0.06 or 0.09 mm. Physical testing pending. No slide, rotary or Wi-Fi setup. See the [Longer Nano record](machines/longer-nano.md). |
| Longer Nano Duo (450 nm blue, 1064 nm infrared) | Serial (921600 baud) | Experimental | **Never run on a physical machine by the project.** One built-in preset per laser source on the GRBL adapter: 160 x 140 mm, front-left origin, S0-1000 at constant power. Stock jobs enter engraving mode, send `M98`, select the laser and finish with `M99`. Framing omits both job commands. The device profile maps `T0M6` to blue and `T1M6` to infrared. Physical source selection remains unverified. Wear eye protection rated for both 450 nm and 1064 nm. The infrared beam is invisible. No extension, conveyor, rotary or Wi-Fi setup. See the [Longer Nano record](machines/longer-nano.md#nano-duo). |
| Creality Falcon T1C (450 nm blue, 1030 nm infrared) | Serial (115200 baud) | Beta | The dual-source preset selects blue or infrared per layer and frames with visible blue by default. Separate single-source presets remain available. GRBL, 120 x 120 mm, front-left origin, S0-1000. Physical testing pending: wear eye protection rated for both 450 nm and 1030 nm (the infrared beam is invisible). Focus with the machine's own controls. No air, rotary, camera or Wi-Fi setup. See the [Falcon T1C record](machines/creality-falcon-t1c.md). |
| Monport Mega, Mega S, Mega Lite | USB serial (230400 baud) | Beta | Manual focus only. Confirm the 690 × 350 mm field and rear-left origin. No automatic thickness measurement or Z motion. Physical testing pending. |
| [Creality CR-Laser Falcon 5W, 7.5W and 10W](machines/creality-cr-laser-falcon.md) | USB serial (115200 baud) | Beta | Stock CV-30 controller and 400 × 415 mm frame only. Verify front-left zero and power scale. Physical testing pending. |
| LOKLiK iEngrave 10W (LEF01) | USB serial (921600 baud) | Beta | Confirm the 300 × 300 mm field, rear-left zero and both axis directions against the factory settings. Check the power scale and laser mode. Other variants are outside this scope. Physical testing pending. |
| Makerbase MKS LS ESP32 PRO V2.2 | USB serial (GRBL) | Experimental | Custom builds only. Replace the example travel with the measured limits of your machine. Verify origin, directions and GRBL settings before moving. |
| FLUX [beamo](https://support.flux3dp.com/hc/en-us/articles/8690658439055), [HEXA](https://support.flux3dp.com/hc/en-us/articles/8722287935247) and [Beambox Pro](https://support.flux3dp.com/hc/en-us/articles/8723361480719) | USB serial (230400 baud) | Experimental | Use the bridge cable and check the panel for the USB icon. Confirm the field (300 × 210, 730 × 410 or 600 × 375 mm respectively). Home at the machine and verify rear-left zero. |
| FLUX [Beambox II](https://support.flux3dp.com/hc/en-us/articles/11439024900751) | USB-B (230400 baud) | Experimental | This model has its own start and end commands. Use current firmware, confirm the 600 × 375 mm field, check head clearance and verify rear-left zero. |
| FLUX Beambox 40W | USB serial (230400 baud) | Experimental | Original 400 × 375 mm model with the FLUX bridge cable. Check for firmware 4.2.1 or later and the USB icon at the panel. Home the machine and verify rear-left zero before using Absolute Coordinates. Manual homing only. Physical testing pending. See the [manufacturer setup guide](https://support.flux3dp.com/hc/en-us/articles/8723361480719-LightBurn-Bridge-Cable-Beambox-Pro). |
| ComMarker Omni 1 UV, 70 mm and 150 mm lenses | JCZ USB | Beta | Import the factory correction file for the fitted lens. Use the manufacturer’s procedure to check field dimensions and axis orientation. Physical UV framing is disabled. Physical testing pending. |
| WeCreat Lumos and Lumos Flex (455 nm blue, 1064 nm infrared), Lumos Fiber 50W (1064 nm) and replacement 10 W diode | Serial (1000000 baud) | Experimental | **Never run on a physical machine by the project.** The dual-source GRBL preset sends the manufacturer's start commands and selects blue or infrared per layer. Framing defaults to blue. Single-source presets remain available. 116 x 116 mm, rear-left origin, S0-1000. Jobs are sent one line at a time, because this controller departs from standard GRBL: it reports Idle while a job runs, so Beam Bench may show a job as finished early. No cover interlock is documented. Wear eye protection rated for both 455 nm and 1064 nm. The infrared beam is invisible. The Lumos Flex and Lumos Fiber 50W have presets of their own with their own start commands. Not for the Lumos Ultra. See the [Lumos record](machines/wecreat-lumos.md). |
| WeCreat Lumos Fiber 50W | Local Wi-Fi | Beta job transfer | Verify the installed head and start with the machine button. Pointer framing, monitoring and controls are Experimental. Physical testing pending. See [Wi-Fi operation](machines/wecreat-lumos.md#local-wi-fi-file-transfer). |
| Lumos replacement 10 W diode | Local Wi-Fi | Experimental | Job transfer, physical start, monitoring and controls. No Wi-Fi framing. Physical testing pending. |
| WeCreat Vision Pro 45W | USB serial (500000 baud) | Experimental | 500 × 320 mm. Job setup, pause and stop are unconfirmed. Keep the lid closed and stay at the physical controls. No Wi-Fi or camera support. See the [Vision record](machines/wecreat-vision-vista.md). |
| WeCreat Vision (20W / 40W), Vista (10W / 20W) | Serial (500000 baud) | Beta | **Never run on a physical machine by the project.** GRBL presets with the manufacturer's start and end commands: 420 x 290 and 415 x 295 mm, rear-left origin, S0-1000. Jobs are sent one line at a time. Owners report that opening the lid does not stop a job sent by other software: keep it closed and use Stop. See the [Vision and Vista record](machines/wecreat-vision-vista.md). |
| xTool V2 lineup (F1, F1 Ultra, F2 Ultra MOPA+Diode, F2 Ultra UV, P2, P2S, P3, X1) | Network over Wi-Fi, Ethernet, or USB network interface (`201.234.3.1`, TLS WebSocket port 28900) | Beta | **Never run on a physical machine by the project. Tested with reference files and virtual controllers. Physical validation is pending.** Dual TLS WebSocket transport with physical button-press pairing (saved pairing tokens are stripped on `.bbprofile` export), MD5-verified job uploads (`.xf` tar for F1/F1 Ultra/F2 Ultra/F2 Ultra UV, `.bgcode` for P2/P2S/P3, `PROCESSING.zip` for X1), framing and `Measure` autofocus (both disabled on P2/P2S, framing disabled on F2 Ultra UV), native camera snapshots (with factory calibration-grid straightening), pause, and confirmed stop. Rotary and untested F2 Ultra Z-stepping remain disabled. Wear eye protection rated for every active laser source. |
| xTool F1 (455 nm blue, 1064 nm infrared), F1 Ultra (455 nm blue, 1064 nm fiber) | Network over the USB cable (`201.234.3.1`, port 8780) | Experimental | **Never run on a physical machine by the project. Older machine firmware only:** newer firmware refuses this connection (use the xTool V2 adapter above for current firmware). One built-in preset per laser source on the GRBL adapter: 115 x 115 mm or 220 x 220 mm, rear-left origin, S0-1000. Each job sends the manufacturer's start and end commands and selects its laser. Whether the machine answers the status query Beam Bench needs to connect is not known. Wear eye protection rated for both 455 nm and 1064 nm. The infrared beam is invisible. No rotary, slide, conveyor, camera or Wi-Fi setup. See the [F1 record](machines/xtool-f1.md). |
| xTool D1 5W/10W, D1 Pro 5W/10W/20W/40W blue diode and 1064 nm IR | USB serial at 230400 baud, or Wi-Fi HTTP 8080 and status WebSocket 8081 | Beta | Native acknowledged USB streaming (strict one-line pacing with `[MSG:Pgm End]` tail-completion handling) or verified Wi-Fi file upload, physical-button start, vector/raster, required laser-off frame and confirmed stop. USB resumes with the physical button after Resume. Current Position with laser spot or calibrated crosshair offset. The IR presets start with offsets disabled. Physical validation pending. No extension, rotary, jog/home/fire or automatic air. |
| xTool S1 10W/20W/40W blue diode and 2W IR | USB serial (GRBL, 115200 baud, synchronous one-line streaming) | Beta. Experimental for the 2W IR module | **Never run on a physical machine by the project.** Blue presets use 498 x 319 mm and M4, and start each job with the S1's startup commands. The 2W 1064 nm IR preset uses 470 x 305 mm and M3. All use rear-left origin and S0-1000. No Wi-Fi/V2, rotary, or conveyor setup. See the [S1 record](machines/xtool-s1.md). |
| xTool M1 (original 5W/10W, not M1 Ultra) | Network (HTTP port 8080 over Wi-Fi or the USB network interface) | Beta | Native M1 file upload with vector and raster jobs, material-thickness focus calculation, physical-button start, status polling, pause/resume, cancel, and emergency stop. Physical validation pending. Framing, camera alignment, blade mode, rotary mode, riser/open-plane focusing, jogging, homing, and raw G-code are not exposed. |
| Aliencell X1 and X1 Lite | Wi-Fi | Beta for X1-compatible job transfer and framing | Choose the [matching head and platform](#aliencell-setup). Start, pause and stop at the laser. Physical testing pending. |
| Aliencell X1 | USB serial, 115200 baud | Beta | Choose the preset for the installed firmware and head. Home and focus at the machine. Check clearance for Z motion at job end. |
| Aliencell X1 Lite | USB serial, 115200 baud | Experimental | Firmware requirements are unconfirmed. The presets use X1 commands without the Z return. Check the factory profile for your head before use. |
| Aliencell E1 | Wi-Fi or USB serial | Experimental | 10 W and 20 W blue diode only, 305 × 305 mm. X1 archive acceptance and USB job commands remain unconfirmed. The IR head is unsupported. |
| Generic GRBL-compatible | Serial or Network (TCP) | Beta | Explicit fallback for unidentified or rebranded GRBL-compatible firmware. Job, frame, jog, unlock, origin, and pause/resume are available; homing remains hidden. |
| Standard Marlin | Serial | Beta | Requires a standard Marlin `M115` identity with `Cap:EMERGENCY_PARSER:1`. Supports vector, raster, perforation, frame, custom G-code, air-assist, Z-offset, finish-position, optional profile-selected `M106`/`M107` fan-PWM laser mode, finite acknowledged `G91`/`G0`/`G90`/`M400` jogging (no continuous hold-to-jog), profile-gated `G28` / `G28 X Y` homing, idle `M114` position readback, `G92 X0 Y0` user origin, host-boundary pause/resume (`M5` + `M400`, or `M107` + `M400` in fan-PWM mode), deadman manual fire, and emission-time rotary mode. Cancel (`M112`) requires reconnecting. |
| Snapmaker 2.0 | Serial | Beta | Requires an exact Snapmaker 2.0 firmware identity and uses its documented 0–255 PWM laser-power commands. Supports jobs, framing, finite acknowledged `G91`/`G0`/`G90`/`M400` jogging (no continuous hold-to-jog), profile-gated `G28` homing, idle `M114` position readback, `G92 X0 Y0` user origin, host-boundary pause/resume (`M5` + `M400`), deadman manual fire, and emission-time rotary mode. Cancel (`M112`) requires reconnecting. Artisan is not included in this row. |
| Smoothieware | Serial | Beta | Requires an exact Smoothieware identity and an enabled laser configuration. Supports jobs, framing, finite acknowledged `G91`/`G0`/`G90`/`M400` jogging (laser-off `G0`, no continuous hold-to-jog), profile-gated `G28` / `G28 X Y` homing, idle `M114` position readback, `G92 X0 Y0` user origin, host-boundary pause/resume (`M5` + `M400` with `M221` restoration), deadman manual fire (`fire` / `fire off` + `M5`), and emission-time rotary mode. Cancel (`M112`) requires reconnecting. |
| OMTech Pronto 35, 40, 45, 60, 75 and Pronto U1 40, 45, 60, 75 | Ruida Ethernet (UDP 50200) or FTDI USB serial | Beta | The Pronto 75 defaults to rear left. The U1 75 and all other listed models default to rear right. Confirm the home corner at the controller. Physical testing pending. |
| Ruida RDC6442S and compatible variants | Network (UDP port 50200) or Serial USB (FTDI VCP, 115200 baud) | Beta | Native vector/raster jobs, zero-output framing, XY home, finite output-disabled XY jogging, Z or U table jogging and optional automatic height changes on connected jobs, pause/resume, cancel, completion confirmation, fresh position capture, stored file management, rotary setup, verified settings writes and controller-file cleanup over Ethernet UDP or FTDI VCP USB serial (`0403:6001` with hardware RTS/CTS flow control). Connection requires working Ruida identity and machine-status replies. Physical testing pending. |
| Lihuiyu M2/M3 Nano | USB (`1a86:5512`) | Beta | Stock K40-class CH341 board in M2-compatible mode. Supports vector/raster jobs, perforation, zero-output framing, home, unlock, finite XY jogging, pause/resume, cancel, and completion status. Physical testing pending. |
| JCZ LMC galvo board | USB (`9588:9899`) | Beta | **Never run on a physical machine by the project. Tested with reference transcripts and a virtual board. Physical testing is pending.** Fiber, CO2, or UV source. Vector marking, timed dots on non-rotary jobs, binary fills as hatch lines, pointer framing for non-UV sources, pause/resume, stop, completion status, experimental split-by-width rotary marking, and DIY field calibration exporting `.cor` lens correction tables. Height pictures as 3D Sliced (Experimental). Grayscale image marking and optional motorized Z focus steps are available. XY jogging and homing are unavailable. Disconnect before changing a lens slot and reconnect to load its correction table. One safety notice is shown before the first connection to each board. See [JCZ Galvo Notes](#jcz-galvo-notes). |
| Gweike G3 (BSL galvo board) | USB (`04b4:1004`), jobs on Windows, macOS and Linux (not yet run from Linux) | Supported | Run on one Gweike G3, where it marked with both the fiber and the diode source. Board status, job start and stop, framing, lift and autofocus controls, camera positioning and the work light. Experimental split-by-width galvo rotary and DIY lens-map field calibration are software-tested, with physical testing pending. **Setup can import a galvo laser's own factory values on 64-bit Windows and on macOS through the software that came with the laser, and on Windows, macOS and Linux from the laser itself. On Windows it goes directly over USB, which needs a USB driver for the board (see [Windows USB driver for the laser](#windows-usb-driver-for-the-laser)). On macOS and Linux jobs, framing, the lift and the work light go directly over USB, and so does autofocus on macOS.** See [Gweike G3 Notes](#gweike-g3-notes). |
| Other lasers with a BSL galvo board, such as the Gweike G2 | USB (`04b4:1004`, under any board name) | Beta. Experimental for the ACMER PM (controller variant unconfirmed, no jobs yet) | **Never run on a physical machine by the project.** The board cannot say which laser it is in, so these lasers use the BSL board driver: **Set up galvo laser** reads the laser and saves one that is not a Gweike G3 as another laser. Fiber, UV and CO₂ presets can run jobs with standard values. Physical framing is disabled on UV lasers. Setup reads the laser’s own settings. A laser with two sources needs setup first. A bug report from one of these lasers carries what setup found and how the board answered. See [Other lasers with a BSL board](#other-lasers-with-a-bsl-board). |
| TopWisdom work area and head position | Local USB (`1fc9:201e`) | Experimental | Read-only snapshot on request. |
| Monport Reno45 and Reno65 Pro / Pro Vision with TopWisdom | Local USB (`1fc9:201e`) | Beta for file transfer | Verify the file and start at the panel. USB stop and return-to-zero requests are Beta on Reno45 Pro and Pro Vision only. Physical testing pending. |
| TopWisdom (`.out`), Trocen (`.ud5`) | **Offline file export only** (no live controller connection) | Beta Offline Export | **Never run on physical hardware by the project. Byte-for-byte golden parity against open-source reference encoders matching AutoLaser V3.5.4 and LaserCAD V8.29.6; physical validation is pending.** Exposed strictly as offline machine-file exporters (`beambench export machine-file --format topwisdom\|trocen`, Laser panel **Save .out** / **Save .ud5**, and File / Laser Tools menus), not as live controllers. Refuses rotary, Z moves/offsets, and grayscale modulation; older Trocen AWC608/AWC708 compatibility is unconfirmed on hardware. Dot Mode, powered pauses and per-pass Z movement are unavailable. |
| HPGL (`.plt`) | **Offline file export only** (no live controller connection) | Experimental Offline Export | **Never run on physical hardware by the project.** Exposed strictly as an offline machine-file exporter (`beambench export machine-file --format hpgl`, Laser panel **Save .plt (Experimental)**, and File / Laser Tools menus), not as a live controller. Vector-only (40 plotter units/mm) and ignores laser power modulation. Dot Mode, powered pauses and per-pass Z movement are unavailable. |

Auto-detect is also available for Serial and Network connections. Serial
detection first uses non-resetting, read-only probes. It preserves each attempt
in the diagnostic report and distinguishes an unavailable port, a port that
opened but remained silent, unreadable traffic, and an inconclusive identity.
GRBL-family detection tries the configured rate and the common rates from 9600
through 921600; Marlin tries the configured rate, 250000, and 115200; and
Smoothieware tries the configured rate and 115200. Beam Bench activates a named
adapter only when the controller provides matching identity evidence. If
identity is inconclusive, it asks the user to choose a controller instead of
silently treating the machine as GRBL. The complete probe and reset policy is
recorded in the [controller detection matrix](controller-detection-matrix.md).

## Community-Verified Machines

Owners can submit physical-machine verification reports directly from Beam Bench
using **Share machine test results** beside the preset picker in **Machine
Profiles** or **Device Settings** (no account required). The built-in 5-step
**Hardware Verification Checklist** records **Pass**, **Fail**, **Not run**, or
**N/A** for connect & identity/status, zero-power jog & frame, low-power test
mark, pause & resume, and hardware Stop / Cancel, along with firmware version
and hardware modifications. Reports go to Beam Bench's existing privacy-minimized
intake and are reviewed before any model is added below. See the
[owner validation process](machine-presets.md#owner-validation) for full details.

Each row in this table covers **only** the exact reported model, controller
adapter, firmware/hardware modifications, and operations tested. A report never
establishes brand-wide compatibility, and a community-tested preset does not
automatically remove a controller adapter's `Experimental` status above.

| Model | Controller Adapter | Tested Operations | Beam Bench Version | Firmware & Hardware Scope | Evidence Record |
| --- | --- | --- | --- | --- | --- |
| *(No community-verified owner reports finalized yet)* | — | Submit results via **Share machine test results** in Beam Bench | — | Exact model, firmware, and stock/modified scope recorded on review | [Owner validation process](machine-presets.md#owner-validation) |

## Homing and motion estimates

Before homing, Beam Bench waits for an idle GRBL controller to acknowledge
`M5 S0`. Marlin and Snapmaker acknowledge `M5`, or `M107` for a Marlin
fan output. An unanswered command can leave a late reply on the connection.
Check the machine and reconnect before retrying. At GRBL's startup homing
lock, Beam Bench checks the reported output instead of unlocking the laser.

For GRBL vector and frame estimates, Beam Bench uses the profile's XY
acceleration and the controller's `$11` junction deviation. Older profiles
with acceleration but no saved deviation use 0.01 mm until the next sync.
With unknown acceleration the estimate uses distance and speed alone.
These calculations never write controller settings or alter a toolpath.

## 3D Sliced on GRBL gantries

Select a GRBL, grblHAL or FluidNC gantry profile. Import a height map and
choose **3D Sliced (Experimental)** in the image layer’s **Mode** menu.
New gantry stacks start with four passes. Darker areas receive more passes.
**Negative Image** reverses that mapping. The resulting depth depends on
the material and engraving settings. Test on scrap first.
Slicing does not require a Z axis or move focus between passes.

Set **Line Interval**, **Scan Angle**, **Angle Increment** and **Overscan**.
Allow room for unpowered travel beyond both ends of each row. The normal
GRBL power mode, scanning offsets and workspace checks apply. Review the
speed, power and spacing when moving a project between machines.

Cleanup starts off. When enabled on a gantry, a new cleanup pass uses the
layer’s feed rate and spacing. **Clean whole image** includes white areas
and previously transparent backgrounds. Preview shows the first cleanup
footprint and estimates the full schedule.

The pass counter follows G-code acknowledgements. The controller may
still have motion buffered. After stopping, check the work before choosing
**Start at pass**. This reruns that entire pass and keeps the original
scan angles and cleanup schedule. Saved G-code continuations use their
own line-based progress. Physical testing of GRBL slicing is pending.

## Connecting

1. Open the Laser panel or **Devices > Connection**.
2. Choose **Serial (USB / COM port)** for a controller that appears as a serial
   port, **Network (Wi-Fi / Ethernet)** for a network controller, or
   **Direct USB** for a Lihuiyu M2/M3 Nano board or a JCZ LMC galvo board.
3. Choose the controller. Experimental choices carry the label directly in
   this list.
4. Select the serial port, enter the network host and port, or select the USB
   device, then choose **Connect**.

GRBL-family network connections require a raw TCP/Telnet G-code endpoint.
Enter the controller's reachable IP address or hostname and its configured
streaming port. Beam Bench defaults to port 23; use the firmware's port if it
is different. A browser-based control page or WebSocket-only endpoint is not
supported by this GRBL connection path.

GRBL and Generic GRBL-compatible can use this connection as well as FluidNC
and grblHAL. Network validation requires a fresh GRBL status reply, no active
motion, and no reported laser output. When Auto-detect cannot identify the
firmware, select GRBL or explicitly opt into Generic GRBL-compatible. Existing
firmware mismatch checks still apply. The generic TCP paths have loopback
regression coverage; physical Wi-Fi controller testing remains outstanding.

For LaserPecker LX2, choose **LaserPecker** with the Network
connection; the form defaults to `192.168.253.1` and TCP port `8888`. For the
other listed LaserPecker models, choose Serial and apply the matching built-in
machine preset; it supplies the 460800 baud rate and model-specific job settings.
For the original xTool M1, choose **Original xTool M1** with the
Network connection and port `8080`. Enter the Wi-Fi address shown by the laser's own software, or use
the USB network address when the machine is connected by USB. The form defaults
to `201.234.3.1` on Windows/Linux and `201.234.4.1` on macOS. Apply the built-in
**xTool M1 (Original)** preset, then set **Material Thickness** before sending a
job. Beam Bench uploads the job and shows **Ready to run**; close the lid and
press the physical button on the M1 to start it.
For Ruida Ethernet controllers, including RDC6442S and RDC6445G, use the
controller's IP address and UDP port 50200. For a
stock K40/Lihuiyu board, choose USB; Beam Bench lists only matching CH341
`1a86:5512` devices and validates the controller before entering Ready.

### Aliencell setup

Check the platform yourself. The controller reports the fitted module,
but cannot tell Beam Bench which surface is in use. Both the
[X1](https://wiki.aliencell.com/docs/x1-series/specifications) and
[X1 Lite](https://wiki.aliencell.com/docs/x1l-series/specifications)
use rear-left zero. These are the maximum Wi-Fi work areas.

| Head | Slats or honeycomb | Base plate |
| --- | --- | --- |
| 20 W or 40 W | 610 × 465 mm | 593 × 465 mm |
| 60 W | 595 × 455 mm | 581 × 455 mm |

**Wi-Fi** uses ports 6688, 6699 and 3661. Beam Bench checks the module
and waits for confirmation of idle before sending a frame or an X1-format
`.al` job. After a head change, select the matching preset and prepare
the job again. Jobs wait for the physical button. Stop can cancel a
pending job while armed. **Once a job starts, use the machine controls
to pause, resume or stop.** Software jog is unavailable. Camera snapshots
use two views on wide beds or a single view where available. Physical
camera alignment, rotary and automatic focus are outside the Beta scope.

**USB** uses GRBL at 115200 baud. For X1, check the
[firmware guide](https://wiki.aliencell.com/docs/x1-series/usage/firmware-update).
From 1.0.74, use the preset with that version in its name. It uses the
smaller base plate dimensions on either platform and returns Z to zero
after a job. Earlier X1 firmware uses the legacy preset, which homes and
disables the motors at the end of a job. Verify travel and Z clearance
before running. Frames skip these commands and keep laser power off.
Saved machines keep their existing commands. Apply the matching preset
to use the new settings.

**X1 Lite and E1 USB** require separate verification. The X1 firmware
threshold applies only to X1. Check the origin, work area and job commands
against the factory profile for your head. Home and focus at the machine.

**Share machine test results** lets you report a connection without running
a job. While connected, you can preview the available firmware and driver
details. USB reports include cached power scale and laser mode settings
when available. Wi-Fi reports include the module, controller state and
last frame status for the selected profile. A completed frame means the
controller reported framing and then idle. Mark frame placement as passed
only if you saw the expected outline in the right place. Leave any checks
you skipped as **Not run**.

### GRBL grayscale clustering

**Experimental, off by default.** In a GRBL profile, choose buffered
transfer and enable grayscale clustering only for a controller whose
firmware supports multiple power samples per move. During connection,
Beam Bench looks for a single `[CLUSTER:n]` reply to `$I` followed by
`ok`, with a limit from 2 to 16. A missing or ambiguous reply leaves
the ordinary output in use. Reconnect after a controller reset.

Clustering groups equally spaced pixels on horizontal or vertical
grayscale rows with dynamic power and absolute coordinates. It keeps
the direction, feed, overscan and row endpoints. Rotary jobs, constant
power, custom dialects and standalone exports use ordinary moves.
A stopped clustered job needs the same profile option and controller
capability before it can continue. Check a small sample before using
clustering for production.

### GRBL And Acknowledged G-Code Rotary Notes

Beam Bench provides an Experimental generic rotary workflow for standard GRBL,
FluidNC, grblHAL, explicitly selected Generic GRBL-compatible, Standard Marlin,
Snapmaker 2.0, and Smoothieware sessions. In
the active machine profile, enable **Rotary Attachment**, then choose a roller
or chuck, the controller axis used by the attachment (X, Y, Z or A), its travel
per rotation, and the relevant diameter. A-axis mapping requires grblHAL,
FluidNC, Marlin or Smoothieware. Standard GRBL and Snapmaker do not support
this mapping. The Z choice covers machines with a
dedicated rotary port that is presented to G-code as the Z axis, including the
Genmitsu Kiosk rotary interface arrangement.

Artwork, preview, and jogging stay expressed in millimetres along the object's
surface. The rotary dimension of the workspace becomes the circumference of the
configured workpiece. Beam Bench converts that surface motion to controller
coordinates at output time and compensates feed rates for the mapped axis.

Rotary jobs must use **Start From Current Position**. Park the laser at the job
start, save the profile, and verify direction and calibration with a low-speed,
laser-off jog before framing or running a job. Homing, Machine Zero, and other
absolute positioning are disabled while rotary mode is active. Z-axis rotary
mode also disables manual/job Z motion, layer Z offsets, and focus-test motion.
Beam Bench does not silently change controller soft limits or persistent GRBL
settings, so the machine's rotary wiring and firmware configuration must already
permit the selected axis to move safely.

This generic mapping does not cover LaserPecker's vendor-specific accessory
modes, Ruida or other DSP controllers, or galvo cylinder marking. Those remain
separate controller-specific workflows.

SainSmart's [Genmitsu Kiosk product page](https://www.sainsmart.com/products/kiosk-laser)
identifies its MD18/MD19 rotary interface; always follow the machine and rotary
manufacturer's wiring instructions for the specific hardware.

### CLI And Local API

The standalone CLI uses the running app's Local API. Enable **Settings >
General > Local API**, then use the explicit connection command for the
machine's transport:

```bash
beambench-cli machine connect-serial --port /dev/ttyUSB0 --controller marlin
beambench-cli machine connect-serial --port /dev/ttyUSB0 --baud 460800 --controller laser-pecker
beambench-cli machine connect-network --host 192.168.253.1 --controller laser-pecker
beambench-cli machine connect-network --host 201.234.3.1 --controller xtool-m1
beambench-cli machine connect-network --host 192.168.1.100 --controller xtool-d1
beambench-cli machine connect-network --host 192.168.1.100 --controller ruida
beambench-cli machine list-lihuiyu-usb
beambench-cli machine list-jcz-usb
beambench-cli machine connect-jcz --bus-id 20 --device-address 7 --port-numbers 1,3 --source fiber
```

Serial controller values are `auto-detect`, `grbl`, `fluid-nc`, `grbl-hal`,
`laser-pecker`, `xtool-d1`, `marlin`, `snapmaker`, `smoothieware` and
`generic-grbl-compatible`. For network connections, `auto-detect`, `fluid-nc`
and `grbl-hal` default to TCP port 23. The other network defaults are
`laser-pecker` (8888), `xtool-m1` and `xtool-d1` (8080), `xtool-v2` (28900),
`ruida` (UDP 50200) and `aliencell-wifi` (6688).
`list-lihuiyu-usb` returns the bus, address, and physical port chain needed
by `connect-lihuiyu`. `list-jcz-usb` does the same for `connect-jcz`, which
also needs `--source fiber` or `--source co2` (there is no default) and, the
first time a board is connected, `--accept-first-use-warning`.

The corresponding Local API routes are:

- `POST /api/v1/machine/connect/controller/serial`
- `POST /api/v1/machine/connect/controller/network`
- `POST /api/v1/machine/connect/controller/continue`
- `GET /api/v1/machine/usb/lihuiyu`
- `GET /api/v1/machine/usb/jcz`
- `POST /api/v1/machine/connect/usb`

Serial and Network calls may return a backend-owned `challenge` when Auto-detect
needs a controller choice or when detected identity disagrees with the selected
adapter. Pass its `attempt_id`, the chosen `selection`, and any returned mismatch
decision to the continuation route. The CLI prints the equivalent
`continue-controller` command when this occurs.

### Original xTool M1 Notes

This row targets the original enclosed xTool M1 5W and 10W machines. It does
not target M1 Ultra. The original M1 is not a serial GRBL device. Its USB cable
creates a network interface, and the same HTTP controller can be reached at the
machine's Wi-Fi address. xTool documents USB and Wi-Fi connectivity, a 385 ×
300 mm laser work area, a 0 to 16 mm baseplate focusing range, and the physical
button step that starts processing after software preparation.

Beam Bench probes the read-only M1 status and identity endpoints before it
enables controls. It recognizes explicit M1 model/name evidence and the known
40.18 firmware family, but the upload protocol is selected by observed
capabilities rather than by one hard-coded patch version. Optional identity
calls may be absent on older firmware. An unknown status or ambiguous upload
enters recovery and is never retried automatically.

The first Experimental scope intentionally uses **Process on baseplate** only.
Material thickness must be from 0 through 16 mm. Beam Bench calculates the M1
focus target from the observed 17 mm zero-thickness reference and rejects an
unsafe result. The compiler emits the small command subset accepted by the M1,
uses integer S0-1000 power, stores exactly one `gcodes.txt` member in an
uncompressed ZIP, selects the Laser tool, and uploads it once. Custom header or
footer G-code and air-assist G-code are rejected instead of forwarded.

The protocol implementation is based on independent interoperability research
from the MIT-licensed [xtm1_toolkit](https://github.com/fritzw/xtm1_toolkit).
Workspace, focusing, connectivity, and physical-start behavior are checked
against xTool's [M1 specifications](https://support.xtool.com/article/1912) and
[M1 operating guide](https://support.xtool.com/article/1650).

### Stock K40/Lihuiyu Notes

The first Lihuiyu row intentionally uses the M2-compatible command set on both
M2 and M3 Nano boards. Laser power remains controlled by the physical machine
panel: Beam Bench converts software power to beam off or beam on and does not
send unverified M3-only power or hardware-parameter commands.

The USB backend uses IOKit on macOS, usbfs on Linux, and WinUSB on Windows.
Windows must bind the controller's `1a86:5512` interface to WinUSB before Beam
Bench can claim it. Beam Bench detects other active Windows drivers before
connecting and shows the driver name with setup guidance. After changing the
driver, reconnect the controller and refresh the USB list. Changing this binding
can prevent the maker's software from using the controller until
its original driver is restored. Beam Bench does not replace Windows drivers
automatically.

If the controller is listed but cannot be opened on Linux, see [USB access on Linux](#usb-access-on-linux).

### Galvo presets and inputs

Galvo catalog presets supply field dimensions and nominal source limits.
Check source type, frequency, mirror orientation and lens calibration against
the actual machine before use. Use a separate profile to preserve an existing
calibration. On BSL, generic stop and door pins cannot be monitored during
marking. The G3 factory cover check is separate.

### JCZ Galvo Notes

**This driver has never been run on a physical machine by the project.** It
was written from an open-source reference and passes against a virtual board,
including a byte-for-byte comparison with the reference on a fixed set of
jobs. Physical testing is pending. Treat every first step as a test, wear
eyewear rated for your source, and keep the machine's own stop in reach.

It is for machines whose controller is a JCZ LMC board (`9588:9899`) with a
fiber, CO2 or UV source. Boards that enumerate as `9588:9980` are waiting for
firmware to be loaded into them. Beam Bench does not load firmware onto
controller boards, so it refuses them with an explanation.

For a non-rotary job, enable **Dot Mode** on a line and set the spacing
and time per dot. Beam Bench positions the mirrors at each point and requests
a stationary exposure. Use 0.1 to 5,000 ms in increments of 0.01 ms. Check
the time carefully before marking. A frame never requests an exposure.

UV sources are limited: 100% power sends the only power value seen on a real UV
machine so far, and lower settings scale down from it. Marks may be lighter
than with the manufacturer's software until this is tested on real hardware.

Connecting needs three choices. None of them is guessed:

- the laser source, fiber, CO2 or UV,
- the field size, taken from the active machine profile's work area, so set
  that to the field of your lens;
- optionally your own lens correction file (`.cor`) for the machine. Without
  one, marks may be distorted towards the edges of the field.

After the first connection, the Machine tab of Device Settings shows **Laser
source limits** for the profile: maximum power, the frequency range and
default, and whether a fiber source is a MOPA with an adjustable pulse width.
Enter them from the laser source's documentation. Beam Bench supplies starting
values only. Each cut entry can then set its own frequency and, on a MOPA
source, its pulse width.

Before the first connection to a board, Beam Bench shows one notice: we do
not own every machine, so this driver has not been run on a real one, and it
is used at your own risk. Until the notice is accepted, only the board's
identity is read. Nothing that can move a mirror or enable a source is sent.
After that there are no further steps: Start is not locked and power is not
limited. Frame with the pointer first and begin at low power by your own
choice.

The notice is shown once per board. That it was accepted is kept in the
settings file in the operating system's configuration folder, so it survives
app updates. The record is keyed on the serial number the board reports,
stored as a hash. If a board reports no serial number, the USB port it is
plugged into is used instead, so moving it to another port shows the notice
again. Importing or resetting preferences does not change the record, and
preference files and diagnostics do not contain it.

Version 0.2.47 also required a pointer dry run before the first mark and
limited the first mark to 30% power. Both were removed because they were
confusing. A board whose notice was accepted in 0.2.47 is not asked again.

Height pictures are supported as **3D Sliced (Experimental)**: an image
layer mode that engraves a grayscale height picture in up to 1000 passes,
with optional cleanup passes. It has been checked on the virtual board only,
never on a physical machine, so depth and finish are untested. Start with few
passes on scrap. A 16-bit picture keeps its full precision. Transparent areas
count as white, as in every other image mode: they are left untouched unless
Negative Image or a whole-image cleanup is switched on. If a job stops, a
message keeps the pass it stopped in, for **Start at pass**.

**Material Test** and **Interval Test** can frame and run on a flat bed.
**Focus Test** is unavailable on galvo controllers. The tests have been
checked with simulated controllers only. Jobs require Absolute Coordinates.
Grayscale image marking is available. Perforation and offset fills are unavailable. Layers
added while the board is connected start at 10% power and 500 mm/s.
Existing layers keep their settings.
Stop sends the full stop sequence and ends with the source closed. It waits up
to two seconds for the board to confirm. If the board does not, Beam Bench
says the laser may still be active and points to the machine's own stop. A
connection that has asked to be reconnected, for example after a lost reply,
keeps asking after a confirmed stop: disconnect and connect again before the
next job.

Two things can only be settled on a physical machine and have not been:

- whether a fiber source is dark while a job is paused. Pause holds the
  board's list and leaves the source as it was.
- whether the board's idle report always means the job has finished on a CO2
  source.

Until owners report on these, do not leave a paused job unattended, and
watch the first jobs through to the end.

The USB backend uses IOKit on macOS, usbfs on Linux, and WinUSB on Windows.
Beam Bench does not install or replace USB drivers. If the board is listed
but cannot be opened on Linux, see [USB access on Linux](#usb-access-on-linux).

To report a result, use **Help > Report a Bug...** and say which machine,
board and source you have and what each step did. Reports from owners are
useful for validating each board and source covered by this Beta driver. The plan and its limits are in the
[galvo feasibility decision](galvo-feasibility.md).

### Ruida Notes

RDC6442S has a dedicated card-ID row. Other Ethernet Ruida controllers enter
the shared adapter only after answering the same read-only identity and
machine-status queries. A version containing `6445G` is shown as RDC6445G;
otherwise Controller Info labels the target unverified and shows its card ID.
Selecting **Ruida** over Network is the opt-in. Beam Bench does not require a
second confirmation or refuse the connection merely because the card ID is new.

The experimental path uses the same acknowledged upload, uniquely named
temporary file, verified cleanup, start/stop status, and completion checks as
RDC6442S. Physical RDC6445G compatibility has not yet been confirmed, so start
with Preview and a zero-output frame and keep the machine's physical stop
accessible for the first job.

Beam Bench never sends a part of a job twice unless the laser asks for it,
because the laser could store it twice. It waits up to 5 seconds for a late
answer. If none comes, it removes the half-sent file from the laser and sends
the job again, at most two more times.
The start command is sent only once. If the laser neither answers it nor starts
to work, Beam Bench stops there and asks you to check the laser.

Ruida controllers can be silent for some seconds, for example while homing or
stopping. Beam Bench keeps the job for up to 10 seconds without an answer, and
for up to 90 seconds while homing. If a stop is not confirmed within about two
seconds, Beam Bench warns you and sends Stop again for several more seconds. Use
the physical stop if the warning appears.

For a motorized bed, set **Ruida lift table axis** to Z or U in the active
machine profile. Match the channel on the controller and set the lift table
feed. Selecting an axis enables manual steps. Automatic moves are off by
default and must be enabled again if you change the axis.

**Automatic table moves have only been tested in simulation.** They follow
programmed heights and do not measure focus. Verify direction and clearance
for the full range of motion before starting. Stay with the machine and keep
Beam Bench connected throughout the job.

1. Use **Absolute Coordinates**. Turn rotary mode off in the profile and
   at the controller.
2. Enable **Move the table between job passes**. Use **Reverse table
   direction** if needed. Set the Z offset and Z step per pass in the cut
   settings. The first pass uses the offset from the initial table height.
   Subsequent passes add the step each time.
3. Start the job from Beam Bench. It checks the controller's reported travel
   and position, sends separate files for successive heights and verifies
   the lift position before starting each file. The table returns to its
   initial height after normal completion. After a stop or failure, check
   the actual height before continuing.

This requires a live connection. A single exported or stored RD file cannot
carry the height changes. The separate Focus Test tool and 3D slices are
unavailable for this workflow.

Ruida supports bounded absolute moves, fresh position capture,
Start From Current Position and User Origin, controller file management,
rotary setup and verified writes to selected controller settings.
For a rotary job, the available wrap height is the object's circumference.
The machine's width still limits X travel.
**Reverse test turn only** changes the direction of the manual test turn.
It leaves the uploaded RD job and controller rotary settings unchanged. Use Apply
& Verify to turn rotary mode off at the controller. Follow the power-cycle and
homing instructions for the machine. Continuous jog, changing the controller's
work origin and manual fire remain unavailable.

For a laser with two tubes, turn on **Two laser tubes** in the machine profile.
Each layer then burns with tube 1, tube 2 or both, and tube 2 can have its own
power and minimum power while both burn. Switching tubes remembers both sets
of powers. Material tests use tube 1. On a laser set up with one tube, every
layer burns with that tube, and Beam Bench says so before a job that asks for
tube 2.

If the heads are separated, enter the position of head 2 minus the position
of head 1 in millimetres along the machine's X and Y axes. Leave both at zero
if the machine already compensates. For tube 2 alone Beam Bench subtracts this
distance from the carriage path. It checks the carriage and the resulting
marking area, including raster overscan. Tube 1 and simultaneous two-tube
paths stay unchanged. The preview and the frame show the artwork. Check
clearance for both heads, particularly when starting from a user origin or
the current position. These paths have been tested in simulation only.

For Ruida USB connections, select **Serial (USB / COM port)** with **Ruida**
at 115200 baud (FTDI VCP `0403:6001` with hardware RTS/CTS
flow control). Beam Bench requires both Ruida card-ID and machine-status replies
before connecting over USB so serial GRBL controllers are never misidentified as
Ruida. On Windows, RDWorks installs FTDI's D2XX driver, which hides the COM
port; install FTDI's VCP serial driver or connect over Ethernet instead. Physical
Ruida USB testing is still pending.

### LaserPecker Notes

With no saved connection, LX1 and LX1 Max default to the LaserPecker
serial adapter. LX2 defaults to LaserPecker over TCP. Saved LX controller
choices take precedence. The named adapter does not support generic
rotary substitution or depth maps.

The built-in profiles cover LX1, LX1 Max, LX2, LP2 Plus, LP4 (including the LP4
Safeguard base engraver), and LP5. LP4 and LP5 have separate 450 nm and 1064 nm
presets so every job selects the intended laser source. The serial path avoids a
DTR reset. Both serial and network LaserPecker paths avoid controller-settings
queries; the official LX2 profile explicitly disables settings fetches, and the
published serial profiles do not require them. Connection readiness comes from
a fresh idle/output-off GRBL status response instead.

LaserPecker's current firmware requirements for third-party G-code control are
LX1 V7009 or later, LX2 V9008.1 or later, and LP5 V8.0.0 or later. The LP1
series and LP1 Plus are not included because LaserPecker does not publish a
compatible desktop GRBL control path for them. LP2 (including LP2
Safeguard) and LP3 are not included because LaserPecker currently documents
those controllers as incompatible with third-party G-code control.
[Slide Extension presets](machines/laserpecker-slide.md) for LP2 Plus, LP4 and
LP5 select `M3031` before each job. Return to the regular preset when the
slide is removed. Rotary mode (`M3032`) still requires a custom profile. On LX2, software Pause and Stop may be
delayed while the current command finishes, so they are not a substitute for
the machine's physical stop or power control.

Profile and firmware facts come from LaserPecker's official third-party software guides
for [LX1](https://support.laserpecker.net/hc/en-us/articles/7639480826895-Operating-LX1-with-Lbrn),
[LX2](https://support.laserpecker.net/hc/en-us/articles/14362951661455-Operating-LX2-with-Lbrn),
[LP2 Plus](https://support.laserpecker.net/hc/en-us/articles/14066572295695-Operating-LP2-Plus-with-Lbrn),
[LP4](https://support.laserpecker.net/hc/en-us/articles/7638927193231-Operating-LP4-with-Lbrn),
and [LP5](https://support.laserpecker.net/hc/en-us/articles/10710301115535-Operating-LP5-with-Lbrn),
plus its current [firmware compatibility table](https://support.laserpecker.net/hc/en-us/articles/9793175374735-Firmware-Compatibility).

### Gweike G3 Notes

See [G3 Ultra setup, parameter backups and feature coverage](g3-ultra-setup.md).

The BSL board driver has been run on one Gweike G3, where it framed,
focused, cut paper with the diode source and marked a black aluminum card with
the fiber source. Other materials, other Gweike G3s, other firmware versions and other
lenses have not been tried.

Beam Bench talks to the board directly over USB on Windows, macOS and Linux.
It does not include or install any driver or calibration file. On Windows
that covers status, Stop, reading the laser's settings, framing, the lift,
autofocus, the work light and jobs. A laser set up this way needs no other
software. From a Windows 10 PC with the USB driver that came with the
laser, one Gweike G3 was set up from the laser itself, framed, moved its lift and
switched its work light, marked with both sources and autofocused both. With
WinUSB the same Gweike G3 was set up, framed, marked with the fiber source and
autofocused both sources.

#### Windows USB driver for the laser

Windows only lets a program reach the board through a USB driver. Beam Bench
works with either of these:

- The USB driver that came with the laser, often on its USB stick. Install it,
  plug the laser in and connect.
- WinUSB, the driver that is part of Windows. A free tool called Zadig can
  assign it: plug the laser in and turn it on, open Zadig, choose
  **Options > List All Devices**, pick the laser's board (USB ID `04B4 1004`,
  named **SEA-LASER** on a Gweike G3),
  choose **WinUSB** and press **Replace Driver**. The laser's own software
  then no longer finds the board. Going back needs the laser's own USB
  driver installed again, and Device Manager's list of drivers may not offer
  it, so use WinUSB only on a PC that does not need the laser's own software.

If neither is set up, connecting says which driver Windows has for the board
and points here.

A galvo laser that was set up in an earlier version of Beam Bench with a separate
controller library has no lens correction of its own. Beam Bench no longer
uses that library, so the Laser panel offers status and Stop only for it. Run
**Set up galvo laser** again to read the laser's own settings.

On every system, Beam Bench reads the board's status directly over USB:
whether the board is ready, whether a job list is running or paused, and its
input and output levels. A galvo laser whose machine has no lens correction of its own
yet, such as one added with standard values, can still connect. The Laser
panel then shows its state and marks the connection as status and Stop only.
The command line also offers `machine read-bsl-board-status` and
`machine read-bsl-ports`. These commands have been tested on one Gweike G3
from macOS and Windows. Linux testing is pending. For Linux permissions, see
[USB access on Linux](#usb-access-on-linux).

**Stop** works there too. It sends the controller's stop command, which also
switches laser output off, then waits up to a second for the controller to
report idle. If the controller does not acknowledge it, Beam Bench says the
stop is unconfirmed and disconnects. Keep the controls on the machine within
reach.

Development builds include **Service tools** under **Connection Diagnostics**
for board readings, frame and artwork simulations, and a timed Stop test.
The test measures how quickly the controller reports idle after cancelling
a wait. **Check job** runs independently of these tools.

The timed test passed on one Gweike G3 from a Mac. Stopping a marking job
from macOS remains untested.

On a flat galvo laser, **Material Test** and **Interval Test** can frame and run.
**Focus Test** is unavailable. These tests have only been run in simulation.

During a single-source galvo job, **Planned source** on the Job card shows **Fiber** or
**Diode** from the job prepared at Start. Editing a layer does not change
that job. The label identifies the software selection. Beam Bench cannot
measure which wavelength the machine emits. The positioning lights alone
cannot tell you which source is marking. Jobs that switch sources omit the
label. The label was checked with simulated jobs.

On macOS, a galvo laser can also run jobs, directly over USB. This needs the machine's own values, which **Set up galvo laser** reads
through the software that came with the laser. That software has to be
installed on the same Mac and must have read the laser once: connect to the laser
in it and use Read Parameters. It is built for Intel processors, so a Mac with
Apple silicon also needs Rosetta. Setup works out the lens correction with that
software once and saves it with the machine. Beam Bench does not include any
part of that software. From a Mac, one Gweike G3 marked with both sources in prepared
test jobs. A long job, and a job on a machine set up on the Mac itself, have
not been run.

On Windows, macOS and Linux, **Set up galvo laser** can also read the laser's settings
from the laser itself: connect it with its USB cable, turn it on and use
**Read from the laser**. No other software is needed. A galvo laser that is already
connected must be idle. Setup reads the same files the laser's own software
reads, and never writes to the laser. Setup then works out the lens
correction from these files itself, so the laser can run jobs from Windows,
macOS and Linux. Where a laser's correction is of a kind Beam Bench cannot work out yet,
setup says so, saves the machine without jobs, and a bug report says which
kind it was. From a Mac, setup read all of one Gweike G3's files this way in about
half a minute, and they matched what the laser's own software reads. The lens
correction it worked out from them matched the laser's own software at every
point checked. Saved settings in a folder are read the same way when the
software that came with the laser is another version than the one Beam Bench
knows, and on Linux, where **Choose folder** reads a settings folder copied
from the laser's software or its USB stick. Opened for a laser that is not a
Gweike G3, such as from the **ACMER PM** preset, setup reads the plugged-in laser
first, not saved settings that may be another laser's. Reading the laser and running jobs have not been run from
Linux.

On a Mac, **Frame** and the lift buttons on the Focus card work for such a
machine too. Framing sends the outline as moves only, with no marking moves,
a batch of laps at a time, and ends with Stop and a move back to the centre.
A lift step is confirmed on the controller's own counter before Beam Bench
reports it. From a Mac, one Gweike G3 framed a 20 mm square and moved its lift by
0.1 mm and by 0.5 mm, up and down. On that Gweike G3 the outline is drawn by the
machine's blue positioning light, which was on before and after framing as
well. Beam Bench does not switch that light, and whether it can mark material
has not been checked. With the laser-power button on the front of that Gweike G3
switched off, framing drew nothing. Stop during a lift step has not been run
from a Mac.

Stopping an engraving can leave the blue positioning dot off to one side.
Stopping an engraving never requests another move. The next **Autofocus** or
**Save focus position** centers the mirrors before measuring the spot. Beam
Bench waits for the controller to acknowledge the move and cancels the
measurement if it fails. The controller cannot verify the optical position of
the dots.

For G3 autofocus on Windows and macOS, use **Set up galvo laser → Read
from the laser** and apply the settings. This reads the camera height table,
focus distance and lift calibration directly over USB. If you import a folder
from the supplied software instead, refresh it with **Read Parameters** first.
Older profiles missing the distance need a fresh import. If the laser still
reports no valid distance, focus manually. Beam Bench keeps old saved heights
out of factory mode. On Windows the factory camera must be in manual
exposure mode. Select the factory camera. Beam Bench does not check the cover switch during standalone
G3 autofocus, focus saves, framing or manual lift moves.
Moving the cover will not cancel these operations. Keep clear of the
moving lift and use **Stop** to interrupt a move. Keep hardware interlocks
active. **Door check** still applies to engraving jobs, including lift
steps between passes.

Each connection starts with **10 mm** selected beside the lift arrows.
Choose a smaller distance for fine adjustments. The available steps
depend on the lift calibration. Each click requests the selected distance.
Beam Bench splits longer moves into smaller steps and checks the
controller's axis counters after each one. This setting only affects
manual moves. For flat work, hover over **Autofocus** or focus it with
the keyboard to check the selected source and imported target distance.

Choose **Autofocus**. This experimental path needs no saved position.
Older saves stay on disk and do not override the imported distance.
Beam Bench reads the height table and focus settings from the connected
controller before centering the mirrors. If they disagree with the import,
the run stops. The checks require one G3 controller and its factory camera.

The camera takes pictures with the blue pilot off and on. Beam Bench searches
around the controller's calibrated path for both dots and checks which spot
changed. It measures separate bright spots individually. The height table
converts the blue spot’s location to a surface distance. The dots can be
apart. A visible spot can still be outside the calibrated height range.
Beam Bench stops if it cannot identify a unique spot within that range.
**Read lift position** shows the controller’s relative Z counter,
which cannot measure material thickness. The imported distance is a target
for repeated camera measurements, never a command to move that far.

With a single factory distance, fiber and diode use the same target.
A distinct secondary setting stops diode autofocus because its meaning
has not been verified. Mixed jobs use fiber even if diode runs first.
A job without a selected source uses the first profile source. There is
no lift adjustment when a job switches sources.

The USB driver supports lift axis 1. The first correction is limited to
1 mm. Beam Bench checks the axis counters after each adjustment. If a
correction is too small for the lift, finish focusing manually.
After confirming the lift response, Beam Bench can group up to three
1 mm steps. Near focus it uses the median of five readings and requires
three consistent detections. The result reports the difference from the
target. Verify optical focus before starting a job. Performance across
materials and machines still needs physical testing, especially on macOS
where the app window controls camera capture.

On profiles using the older saved-position method, first establish a
known focus only for the source you use. Leave the lift and material in place and use
**Focus → Focus position → Save focus position**. Saving centers the
mirrors and measures the spot three times with the lift stationary.
The paired fiber option, where available, takes three pairs. The saved
reference belongs to that camera and computer. This method stops on
conflicting readings and retries a missed spot once with the lift still.

The camera work light is switched directly over USB on every system. **Camera work light** shows on the Laser panel once the laser is
connected, with **On** and **Off**, and can be used while the laser is idle. The
laser does not report whether its light is on, so the switch shows the last
choice made in Beam Bench. `machine bsl-work-light` on the command line does
the same while Beam Bench is not connected to the laser. From a Mac, one Gweike G3
switched its light on and off through the panel and from the command line,
checked each time with a picture from its own camera. A job after switching
the light has not been run from a Mac.

On Linux, autofocus takes its focus pictures straight from the laser's own
camera, as on Windows. Autofocus, framing, the lift and the work light have
not been run on Linux.

The camera can be aligned without clicking marks. **Align automatically**, in
the camera alignment dialog, draws a small outline with the positioning light,
finds it in pictures from the laser's own camera and saves where the bed lies in
the picture. It needs the laser's factory camera calibration, which **Set up
galvo laser** copies from the laser's saved settings, and the laser-power button
on the front of the laser switched on. See
[Camera calibration](camera-calibration.md) for the steps. From a Mac, one Gweike G3
with a flat card under the lens aligned its camera this way with the camera
work light off and on. Squares framed afterwards showed within 0.25 mm of
their real place in the camera view, and the runs agreed with each other
within 0.25 mm across the bed. Stop ended a run at once and left the saved
alignment as it was. Automatic alignment is available on Windows and Linux
but has not been tested on a physical Gweike G3 on either platform.

**Set up galvo laser** adds the laser as a named machine. It is in Device Settings,
on the Profiles tab and, as **Set up this laser**, on the laser's row under
Discovery. It asks no questions: it reads the laser's settings as soon as it
opens. The machine it adds
has a standard 110 mm field and the fiber and diode sources, which is enough to
connect and read status.

**On 64-bit Windows, setup can import a galvo laser's own factory values.** Each Gweike G3 has
its own: field size, lens correction, power curves, pulse settings, door input,
lift steps and the output that selects the source. Framing, focus, the lift and
jobs need them. Setup reads them from the settings the software that came with
your laser saved on the same PC:

1. In that software, connect to the laser and use Read Parameters. Then close it.
2. In Beam Bench, open **Set up galvo laser**. It lists what it found. If it
   finds nothing, choose the folder that software is installed in.
3. Check the values and save.

Setup only reads. It copies the two lens correction tables, the autofocus
height table and the camera calibration into Beam Bench's own data folder and
records where each value came from, which you can open under the profile on
the Connection tab.

Limits to know about:

- Setup reads those settings with files from that software's own installation
  on your PC, and only one version of it is recognised so far. With any other
  version setup says so and reads nothing. The laser can still be added with
  standard values.
- The saved settings omit the diode frequency range and the full range of
  fiber pulse widths. Setup lists both under "Could not find". On an imported
  G3 with adjustable MOPA pulse width, enter whole nanoseconds. Clear the
  field to use the saved pen or press Escape to cancel an edit. Check the
  source specifications for supported widths. Beam Bench checks that a pulse
  fits within one repetition period, including at the highest frequency of
  a Material Test sweep.
- The import has been run on one Gweike G3, where the imported machine framed, moved
  the lift and marked with both sources.
- Jobs go directly over USB once setup has worked out the lens correction
  from these settings. Where it cannot, setup says why and jobs stay off.

What is in place for a prepared PC:

- Before a job and on every status poll during it, Beam Bench reads the door
  input named in the machine profile and refuses to run if it reads as open.
  **Do not rely on this.** On the one Gweike G3 tested, that input read the same with
  the cover open and closed, so the check has not been shown to detect an open
  cover. Keep the cover closed and wear eyewear rated for both sources.
- The **Door check** switch in the Laser panel turns that check off for work
  that does not fit under the cover. It is saved with the machine profile and
  stays off until you turn it back on. While it is off, Beam Bench starts and
  keeps running a job whatever the door input reads, and the panel says so.
  Wear eyewear rated for both sources and keep other people out of the room.
- Stop closes the laser gate first, then stops the board and waits for it to
  report idle. If that is not confirmed, Beam Bench says so and points to the
  machine's own stop.
- A job must use Absolute Coordinates and a single focus height.

To report a result, use **Help > Report a Bug...** and say which laser model and
sources you have and what each step did.

### Other lasers with a BSL board

Some other galvo lasers use the same board as the Gweike G3. Retail listings
name the ACMER PM fiber lasers among them. The board shows in
**Device Settings → Discovery → Scan** as a BSL galvo laser with the USB ID
`04b4:1004`, whatever name it gives itself. The board cannot say which laser
it is in, and the project has run a Gweike G3 only. These lasers are Beta. The
ACMER PM is Experimental. To set one up:

1. On the board's row under Discovery, choose **Set up this laser**. For an
   ACMER PM you can also choose **ACMER PM** under Machine preset on the
   Profiles tab, then **Set up this laser**.
2. Setup reads the laser's own settings by itself. Check the name and save.
3. Connect.

What to expect:

- A laser whose board takes the same commands as the Gweike G3's can connect, show
  its status and take **Stop**. A board that takes different commands does not
  answer, and connecting fails. When the board refuses the command the way an
  older board does, Beam Bench asks it for its status and version, which changes
  nothing on the laser, and puts the answers in the report. It cannot run jobs
  on such a board yet.
- A fiber, UV or CO₂ laser added from its preset can run jobs right
  away, with standard values for its lens and pulses. Sizes can then be off by
  up to about a tenth. Setup replaces the standard values with the laser's own:
  it reads them from what the software that came with the laser saved on this
  computer, or from the laser itself over USB when there is none. The lift
  needs them too.
- Beam Bench blocks physical frames on UV galvos because a pointer request
  may activate the working beam. Use the on-screen preview for placement.
  This includes alignment squares, crosshairs and rotary centerlines.
- For the Sculpfun V5 UV, choose the 70 × 70 mm or 150 × 150 mm preset
  to match the installed lens. Use the factory correction for that lens and
  verify orientation and scale using the manufacturer's procedure.
- The laser source is switched on at the start of a job and off at the end,
  also after Stop. The pointer light is on while framing.
- A laser with one source, fiber or diode, can be read too. Setup sees that
  there is one source and saves it as another laser. Framing and jobs then use
  that source, and no output is switched to select it.
- A laser with two sources but no door input or no switch between its
  sources is saved as another laser too. Without a switch, Beam Bench cannot
  choose a source, so its jobs stop with a message saying so.
- Setup reads MOPA fiber and PWM sources. The settings do not say whether a
  PWM source is UV, CO₂ or diode, so setup takes UV or CO₂ from the preset of
  the laser in use. Choose the preset before running setup. A source of a type
  Beam Bench does not know yet is read as a standard fiber: its jobs set
  power and frequency only, with no pulse width. This has not been run on such
  a laser. If its settings hold no frequency limits or power curve, setup lists
  them as not found, and jobs stop with a message until it has a power curve.
- If the laser's settings name no door input, Beam Bench does not watch the
  door on that laser. Keep the enclosure closed and wear the right eyewear.
- The lift, the work light and the switch between laser sources drive outputs
  of the board. They were worked out on a Gweike G3. On another laser those outputs
  may be wired to something else, and the lift may move the other way, so try
  them with care.

Owners report that the Sculpfun G9, the Mecpow X1 and the Mr Carve M4 use this
board. Each has a blue diode and an infrared laser. The project has not
confirmed any of them. An infrared source of a laser type Beam Bench does
not know is read as a standard fiber, as above. A bug report says which
type it found.

Beam Bench recognizes 12-byte status patterns seen on AtomStack M4 and
Monport GA60 controllers. ACMER PM 30W reports show 12-byte rejections
to settings and status requests. A rejection alone
cannot identify the controller variant. The shared USB ID cannot
establish compatibility either. Framing and marking stay disabled on
these boards. [Offline replay and simulation](cli.md#older-bsl-controller-diagnostics)
can help interpret recordings without connecting a laser.

The Mecpow X1 lift takes an absolute material thickness. Its setup preview
shows motor steps for heights from 0.1 to 80 mm. It cannot move the head.
Use the manufacturer's focus controls. Relative Z steps are disabled.

On the Mecpow X1, the end-of-job signal lets the fan and red aiming dot
return to standby. New X1 presets use output 0, active high, for 50 ms
after a completed mark. Framing, cancellation and failed jobs do not
trigger it. Setup reads the same assignment when both factory source
files specify it and the pin is separate from the source selector.
For an existing profile, verify the wiring before enabling the signal in
the galvo input and output settings. A separate pedal or custom output
setting is preserved during a calibration update.

None of this has been run on a laser other than a Gweike G3. If something does not
work, use **Help > Report a Bug...** and name the laser's make and model. The
report carries what setup found in the laser's settings (names and counts, not
the files), how the machine is set up in Beam Bench, how the board answered
when connecting, and which check stopped a frame or a job. Nothing has to be
looked up or typed in by hand.

To read a board's USB layout without sending it any command, select **Inspect
BSL USB**, or run `beambench-cli machine inspect-bsl-usb` (add `--json` for a
structured report). The inspection lists each advertised interface, alternate
setting, and endpoint with its transfer type, direction, and maximum packet
size. It works without a running Beam Bench host. If a configuration read
fails, the report retains the device identity and the error. Reading these
descriptors does not claim an interface or send controller commands.

## Reporting A Controller Problem

Use **Help > Report a Bug...** when a controller fails to connect or an action
behaves incorrectly. Include the machine and controller-board model, firmware
version if known, operating system, connection type, and what happened. Beam
Bench's diagnostic preview supplies the connection and controller details that
are available to the app.

### TopWisdom USB inspection and file transfer

Disconnect the current session and attach just one idle TopWisdom controller.
In the local machine profile editor, set the firmware type to `topwisdom`
and choose **Read from the laser**. The local CLI equivalent is
`beambench-cli machine read-topwisdom-usb --json`. The snapshot displays the
reported work area and head position without changing profile limits or
sending motion commands. A position reading cannot confirm a job has stopped.

**Beta USB file transfer** covers the Reno45 Pro and Pro Vision
(400 × 300 mm) and Reno65 Pro and Pro Vision (600 × 400 mm) with
TopWisdom. Check the controller, stock bed and rear-right origin at
the panel. The Beta scope is based on matching controller settings
and transfer protocol. Physical testing is pending for both sizes.
Basic and SE variants are outside this scope. Use a
flat, absolute-coordinate job on the stock bed. Use vectors or binary
raster rows. Grayscale, dots, focus moves and rotary jobs are unsupported.
In the Laser panel, open
**TopWisdom USB** and choose **Read bed and head position** to check the
machine. Choose **Send job file** to review the bounds encoded in the
USB file, including any overscan. X increases to the left and Y toward
the front. Beam Bench checks the file length, USB mode, layer records,
checksum and decoded path against the displayed bounds. It checks for a matching bed and
stationary head before writing and reads them again after the write.
Unchanged readings cannot confirm file acceptance. An older job may have
the same name. Verify the new `beambench` file, origin, bounds, speed
and power at the panel before use. If a write fails, reset the controller and check for
a partial file before retrying. Offline `.out` export uses the panel origin.
Always verify positioning when switching between these workflows.

**Request USB stop** is Beta on the Reno45 Pro and Pro Vision and
Experimental on the Reno65 Pro and Pro Vision. A sent request cannot
confirm a stop. Stay at the physical controls. On the Reno45 Pro and
Pro Vision only, the Beta return-to-zero request moves the head to the
controller's XY zero. Clear the path before confirming. This does not
home the machine.

## Not Included In This Release

Live Trocen and TopWisdom job streaming and remote start are deferred, and so are galvo boards other
than JCZ LMC and BSL boards, including JCZ DLC boards. They are not presented
as live controller choices in this release.

Detailed interoperability and licensing boundaries are recorded in the
[Ruida feasibility decision](ruida-feasibility.md) and
[Lihuiyu feasibility decision](lihuiyu-feasibility.md). The cross-controller
research and reporting requirements are recorded in the
[controller detection matrix](controller-detection-matrix.md).

## USB access on Linux

Linux lets a program use a USB device only when a system rule allows it.
Controllers that Beam Bench talks to directly over USB (the Gweike G3, JCZ LMC
galvo boards and Lihuiyu boards) are not covered by the rules a desktop ships
with. Lasers that show up as a USB serial port, such as GRBL machines on
`/dev/ttyUSB0`, are refused too unless your account is in the distribution's
serial group.

When that happens, Beam Bench says so and offers **Allow USB access**. The
desktop asks for the administrator password once, and Beam Bench installs one
rule, `/etc/udev/rules.d/70-beambench-usb.rules`. It gives the person logged
in at the computer access to those controllers and to USB serial ports, and
nothing else. Connect again afterwards. If the connection is still refused, unplug the laser's USB
cable and plug it back in.

On a desktop that cannot show a password prompt, create that file as the
administrator with one line per controller, then unplug the laser and plug it
back in. For a BSL board the line is:

```
SUBSYSTEM=="usb", ATTR{idVendor}=="04b4", ATTR{idProduct}=="1004", TAG+="uaccess"
```

For lasers on a USB serial port the lines are:

```
SUBSYSTEM=="tty", KERNEL=="ttyUSB*", TAG+="uaccess"
SUBSYSTEM=="tty", KERNEL=="ttyACM*", TAG+="uaccess"
```

Deleting the file undoes it. This has been checked without a laser; it has
not been run with a galvo laser plugged into a Linux computer.
