# Galvo Feasibility Decision: Gweike G3 Ultra

Status: **No live galvo driver. Board-independent groundwork may start now.
The wire driver waits for evidence from the physical machine.**

Target machine: **Gweike G3 Ultra, 60 W MOPA fiber (1064 nm) plus 40 W diode
(450 nm), galvo head, 170 or 175 mm square field (Gweike's own documents
disagree)**

Most likely controller: **a BSL-family direct-USB galvo board, not a JCZ LMC
(EZCAD2-style) board. This is inferred, not confirmed for the Ultra.**

Hardware evidence: **not yet collected. The machine has not been delivered.**

Research date: **2026-12-01**

## Short Version

- The G3 Ultra is one variant of Gweike's G3, and one user manual covers
  all variants. That manual installs a Cypress USB driver, and Gweike's
  third-party control guide tells users to add the machine as a BSL-type
  fiber device. A sibling Gweike galvo machine reports itself over USB as
  `04b4:1004 SEA-LASER`, which is the BSL family.
- The only openly documented galvo protocol is the JCZ LMC protocol, through
  the MIT-licensed MeerK40t implementation. Its maintainers state that it
  supports JCZ boards only. No public protocol document or permissively
  licensed implementation was found for BSL boards.
- So the earlier working assumption ("EzCad2 driver means a JCZ LMC board") is
  probably wrong for this machine. A driver cannot be written from documents
  alone. It needs the machine on the bench.
- Recommendation: **conditional go.** Build the board-independent galvo
  foundations and a USB identity capture now. Decide on the wire driver only
  after the arrival checklist below confirms the board.

## Scope

In scope for this decision:

- which controller the G3 Ultra uses and how Beam Bench would talk to it;
- how the two laser sources are selected and parameterized;
- what the planner, job model, layer settings, preview, units, machine
  profile, transport, and stop path would need;
- a phased plan and a capture checklist for the day the machine arrives.

Out of scope: implementing a driver, rotary, conveyor, autofocus and Z-column
control, the built-in camera, Wi-Fi control, relief or 3D engraving, and any
claim that Beam Bench supports galvo machines.

## How Claims Are Marked

| Mark | Meaning |
| --- | --- |
| **[Ultra]** | Stated by a Gweike source that names the G3 Ultra or its 60 W MOPA plus 40 W diode configuration |
| **[G3 family]** | Stated by a Gweike G3 document that does not single out the Ultra |
| **[Sibling]** | Observed on another Gweike galvo model, not on a G3 |
| **[JCZ reference]** | Documented for JCZ LMC boards only. Not known to apply to this machine |
| **[Inferred]** | A conclusion drawn from the items above. Needs the machine to confirm |

## Evidence

### The machine

- The official product page sells "G3 Ultra - 60W MOPA Fiber Laser & 40W
  Diode Laser" as a variant of the G3, next to a 30 W MOPA G3 Pro and
  non-MOPA 50 W, 30 W and 20 W versions. **[Ultra]**
- Sources: 1064 nm fiber and 450 nm diode. **[Ultra]**
- Working area: the product page and the third-party control guide say
  170 x 170 mm (170 x 1000 mm with the conveyor). The user manual's
  specification table says 175 x 175 mm. Use 170 until the machine is
  measured. **[Ultra]**
- Maximum speed 15000 mm/s. **[Ultra]**
- Supported software: Gweike's own GLASER application and one third-party
  application. Platforms: Windows 10 and later, macOS, Android, iOS. The
  manual says the computer software connects by USB and the phone app by
  Wi-Fi. **[Ultra]**
- The machine is two units joined by a data cable: the enclosed head on its
  column, and a control box. The control box carries the power button, an
  emergency stop switch, and the ports: computer (USB),
  rotary, lift power, manual lift, repeat switch, and a Wi-Fi reset button.
  The head has the field lens, a camera and a red light indicator.
  **[Ultra]**
- 16 MP camera, autofocus, software-driven Z height, conveyor and rotary
  options, enclosed by a protective cover the product page calls "OD5+".
  The manual lists CE and FDA under safety certification, states no laser
  class, describes no lid interlock, and tells the user to wear protective
  eyewear. **[Ultra]**
- The manual's parameter table "For G3 Pro/G3 Ultra" uses speeds from 8 to
  2000 mm/s, 30 kHz, power in percent, line spacing of 0.03 to 0.04 mm, and
  fiber pulse widths from 10 to 200 ns. **[Ultra]**
- Retailer copy claims 1 to 4000 kHz and 2 to 500 ns for the MOPA source.
  Gweike's third-party guide confirms the 1 to 4000 kHz setting for "MOPA
  models" **[G3 family]**. The full pulse width range is not stated by a
  Gweike source read for this decision. **[Inferred]**

### The controller board

- The user manual's Windows setup runs `CypressDriverInstaller.exe` from the
  GLASER package before the software is started. A JCZ board would not need
  a Cypress driver. **[Ultra]**
- Gweike's third-party control guide for the G3 instructs: create the device
  manually as a BSL-type fiber device, skip the configuration import, name it
  "G3", and enter a 170 x 170 mm work area. **[G3 family]**
- The same guide tells users to tick both a serial driver and the "EzCad2
  driver" option in that application's installer. This is an installer
  checkbox, not a statement about the board. It was the source of the earlier
  JCZ assumption and is weak evidence. **[G3 family]**
- That application's own driver documentation says a machine whose stock
  software is SeaCAD, SimpleCAD or BSLCAD most likely has a BSL board, and
  gives a Gweike G2 Pro running GLaser as its example of a rebranded BSL
  machine. It says a BSL board appears in Windows under the name `SEA-LASER`
  or as a Cypress FX2LP sample device, and needs the Cypress driver from the
  machine's USB stick. **[Sibling]**
- Gweike's documentation page lists a "Cypress Driver Install" download for
  the G2 and none for the G3. **[Sibling]**
- A forum poster whose post links Gweike's G2 product page published the
  USB descriptor of their machine: `04b4:1004`, manufacturer `SEATHINKING`,
  product `SEA-LASER`, vendor-specific class, four bulk endpoints (2 OUT,
  4 IN, 6 OUT, 8 IN). The thread does not name the brand in its text.
  **[Sibling]**
- JCZ LMC boards instead report `9588:9899` and use bulk OUT `0x02` and bulk
  IN `0x88`. **[JCZ reference]**
- Conclusion: the G3 Ultra most likely carries a BSL-family board and most
  likely appears as `04b4:1004`. Both points need the machine. **[Inferred]**
- GLASER also drives autofocus, Z height, the camera, rotary and conveyor
  modes from the computer, and the phone app works over Wi-Fi. There may be
  a second controller or companion board behind the same USB cable. Unknown.
  **[Inferred]**

### The command protocol

What is documented, for JCZ LMC boards only **[JCZ reference]**:

- Every command is 12 bytes: an opcode and five parameters as little-endian
  16-bit words.
- Single commands (identity, status, reset, write output port, stop) are sent
  alone and answered with an 8-byte reply. The last reply word carries busy
  and ready bits.
- List commands (jump, mark, speeds, delays, power, frequency, pulse width,
  port writes) are packed 256 to a 3072-byte packet, padded with no-ops. The
  host waits for the board to report ready before each packet and starts
  execution with a separate command. The board runs the list on its own
  clock.
- Coordinates are 16-bit with the field centre at `0x8000`. Speeds are sent
  in galvo units per millisecond, so they depend on the field size.
- Initialization reads the serial number and version, resets the board,
  uploads a 65 x 65 lens correction table (or a blank one), enables the
  laser, then sets control, laser, delay and timing modes, standby values,
  first-pulse suppression and PWM values, and closes the fiber master
  oscillator.
- Some clone boards (`9588:9980`) need firmware loaded from a vendor driver
  file every time they power up before they answer at all.

What is known for BSL boards:

- No public protocol description was found. The MeerK40t maintainers say
  their galvo module covers JCZ boards only, that similar hardware underneath
  would not be enough on its own, and that support would need a machine plus
  USB traffic observation. **[Sibling]**
- The board vendor sells a software development kit under a paid one-time
  license, listed for Windows. It is proprietary. **[Sibling]**
- Both families appear to be built around the same USB bridge chip family,
  so a similar 12-byte list layout is plausible. Nothing confirms it.
  **[Inferred]**
- Whether the board needs firmware loaded by the host at power-up is
  unknown. **[Inferred]**

### The two laser sources

- In GLASER the source is a per-object "Light source" setting. The manual's
  tables call the diode "Blue light" and the fiber source "Red light", and
  mix both in one material's recipe (for example blue for cutting, red for
  marking). Pulse width is set only on fiber rows. **[Ultra]**
- So the machine can change source between objects in one job. **[Inferred]**
- Gweike's third-party guide switches sources through the controller's laser
  type setting: "CO2" selects the blue diode, "Fiber" selects the fiber
  source. There is no second device entry. **[G3 family]**
- Images are engraved with an "Accuracy" value (about 500) and a "Dot time"
  in milliseconds instead of a speed, which suggests dot-by-dot image marking
  with a dwell per dot. **[Ultra]**
- For MOPA models the guide selects a JPT-style fiber type, enables the pulse
  width setting, and sets the frequency limits to 1 and 4000 kHz. Non-MOPA
  models use a Raycus-style fiber type. **[G3 family]**
- On JCZ boards, fiber mode sets power as a 12-bit current value, frequency
  as a Q-switch period, and MOPA pulse width in nanoseconds from a fixed list
  of allowed values. The other mode drives a PWM output where frequency and
  duty cycle set the power. **[JCZ reference]**
- So the diode is probably driven as a PWM source and the fiber through the
  standard fiber interface, with the board's laser mode choosing between
  them. How the machine guarantees that only one source can fire, and whether
  anything besides the laser mode changes (an output bit, a shutter, a relay),
  is unknown. **[Inferred]**
- The guide's example layer for the fiber source: 1000 mm/s, 40 % power,
  0.05 mm line interval, 30 kHz. **[G3 family]**

### Framing light

- The guide says to power the machine on before starting the software or
  the blue light may be missing during preview, to place material so the
  blue spot lands on its surface, and to focus by moving the head until the
  red and blue spots meet. **[G3 family]**
- The manual shows a red light indicator on the head, and GLASER offers a
  "Red light outline" option next to its Preview button. **[Ultra]** GLASER
  also uses the words "Red light" for the fiber source, so the name alone
  does not prove the outline is a harmless pointer.
- So there is a red pointer and a blue light, and the two Gweike documents
  point at different lights for framing. Whether any framing light is the
  40 W diode or the fiber source running at very low power, rather than a
  separate pointer, is **unknown and safety critical**. **[Inferred]**
- On JCZ boards the red pointer is one bit of the output port (bit 8 by
  default in the reference, but configurable per machine), and framing is a
  list of jumps with that bit on and the laser gate off. **[JCZ reference]**

### Field and lens correction

- Field 170 or 175 mm square, as noted above. **[Ultra]**
- Galvo 1 is the X axis and galvo 2 is reversed. **[G3 family]**
- The manual says every machine is adjusted at the factory and that GLASER
  runs straight from the files on the supplied USB stick with no further
  setup. It also tells the user to back that stick up. **[Ultra]** The
  per-machine calibration therefore probably ships as files on the stick.
  **[Inferred]**
- The third-party guide skips the configuration import, so the user never
  loads a correction file there. Either the correction also lives on the
  board, or the machine runs uncorrected in third-party software. Unknown.
  **[Inferred]**
- JCZ boards take a 65 x 65 correction table from a `.cor` file at every
  connection. **[JCZ reference]** The third-party application added BSL
  correction file support as a separate item in 2024, so BSL correction data
  is probably not the same file format. **[Inferred]**

### Stop and abort

- JCZ boards: stop is a single command that halts list execution, followed
  by closing the master oscillator, resetting the list and clearing the
  output port. Pause and resume are separate commands. Because the board
  executes lists it has already received, the host must send a stop: closing
  the app or losing USB is not a stop. **[JCZ reference]**
- The control box has an emergency stop switch that, per the manual, shuts
  down power to the equipment. It is reset by rotating it. The manual also
  warns that moving the machine during a job may make it shut itself down.
  **[Ultra]**
- No evidence yet on the software stop command, on what the board does when
  USB is lost mid-job, or on how the cover behaves when opened.
  **[Inferred]**

## Licensing Boundaries

Beam Bench remains GPL-3.0-or-later. See
[`gpl-release-compliance.md`](gpl-release-compliance.md).

- MeerK40t's galvo module is MIT licensed and compatible. It may be used as
  an interoperability reference at the pinned commit already recorded in
  `THIRD_PARTY_NOTICES.md`. If galvo work uses it, extend that notice to name
  the galvo module. Write the Rust implementation independently; do not
  translate the Python line by line.
- That module's clone-board loader embeds firmware byte tables and expects a
  vendor driver file supplied by the user. The origin and license of those
  bytes are unclear. Do not copy them, and do not add any firmware, `.sys`
  driver file, or loader payload to the repository or release packages.
- The module's README notes that an earlier GPL project of the same name was
  replaced by a from-scratch rewrite. Use only the pinned MIT code as the
  reference, not the earlier project.
- Do not add GLASER, SeaCAD, BSLAPP or EZCAD binaries, DLLs, drivers, vendor
  correction files, manuals, or substantial manual text to the repository.
  Files from the machine's USB stick stay on the owner's computer.
- The board vendor's SDK is proprietary and paid. Using it is a stop
  condition, the same rule the Ruida plan sets for vendor SDKs.
- Observing USB traffic between the owner's own machine and its official
  software, to learn how to interoperate, follows the existing rule of
  working from documented behavior, our own observations, and
  user-contributed captures (see the
  [RDC6445G support plan](ruida-rdc6445g-support-plan.md)). Do not decompile
  the vendor software.
- **Stop and alert the owner** if support turns out to need host-loaded
  vendor firmware, a license or dongle check, encrypted or authenticated
  traffic, the vendor SDK, or decompilation. Those are legal review points,
  not implementation choices.
- Asking Gweike or the board vendor for protocol documentation is allowed
  and worth one email. Record any terms attached to what they send.

## Risks

Laser safety comes first. A gantry diode laser moves slowly and the beam is
visible. This machine is different in ways that remove the usual margins.

1. **Invisible, fast, high peak power.** The 1064 nm beam cannot be seen, the
   mirrors reposition in milliseconds, and a 60 W MOPA source has very high
   pulse energy. A wrong command gives no visible warning and no time to
   react. Reflections from metal are also invisible.
2. **The board keeps running without the app.** Lists execute on the
   controller. If Beam Bench crashes, hangs, or loses USB after sending a
   list, the laser may keep firing until the list ends. A stop that depends
   only on the app is not a stop.
3. **Framing may not be harmless.** If the blue framing light is the 40 W
   diode at low power, a wrong mode or power value during "framing" is a
   burn, and the user may have the lid open to place material.
4. **Wrong source.** Selecting fiber when the user meant diode, or the
   reverse, fires the wrong wavelength at the wrong power. Laser safety
   glasses and enclosure windows are wavelength specific.
5. **Source damage.** MOPA sources allow only certain frequency and pulse
   width combinations. Out-of-range values, back reflection, or a wrong
   initialization sequence can damage a source that costs most of the
   machine's price. The third-party documentation warns that galvo settings
   that work on one laser may destroy another.
6. **Wrong geometry.** A missing or wrong lens correction, a swapped axis, or
   a wrong field size puts the beam somewhere other than the preview shows,
   possibly on a clamp or the enclosure wall.
7. **Unknown interlocks.** The manual documents a hardware emergency stop
   that cuts power. It does not document a cover interlock. Beam Bench must
   never be the only thing between an open cover and emission, and the
   emergency stop must stay within reach in every test.
8. **Blind probing.** Sending guessed commands to an unidentified board can
   fire the laser. One of the original JCZ researchers reports an accidental
   firing while working with the pointer.
9. **Driver conflict on Windows.** Beam Bench's direct USB backend needs the
   WinUSB driver. The vendor software needs the Cypress driver. Switching one
   may break the other until it is switched back. macOS needs no driver.
10. **No reference to check against.** For Ruida and Lihuiyu there was a
    published specification or an independent implementation to produce
    golden output. For BSL there is neither, so every byte would rest on our
    own observation of one machine and one firmware version.
11. **Effort with no result.** The research phase can end in "not possible
    within the licensing rules". That outcome must be acceptable.

Safety rules any future galvo adapter must follow:

- no command is sent to an unidentified board, and identity is read-only;
- laser enable, source selection and power are never implied by defaults;
- framing uses an output proven on hardware to be non-burning, or it is not
  offered;
- every list is bounded, checked against the field, and ends with the laser
  off and the source closed;
- stop is reachable between every transfer step, is sent even when status
  reads fail, and is followed by an explicit source-off sequence;
- lost acknowledgement or lost USB enters a recovery state that tells the
  user the laser may still be active and to use the machine's own stop;
- first hardware runs happen with the lid closed, the correct eyewear for
  both wavelengths on hand, and the source physically disabled where the
  machine allows it.

## What Exists In Beam Bench Today

- `crates/beambench-galvo/src/lib.rs` is an emulated session with no
  transport. `register_machine_session` in
  `crates/beambench-service/src/ops/machine.rs` refuses to connect it.
- `ControllerFamily::Galvo`, `ControllerModel::{Ezcad2, Ezcad2Lite, Bsl}` and
  `TransportKind::UsbPacket` exist as labels in
  `crates/beambench-common/src/machine.rs`. `ControllerDriverId` in
  `crates/beambench-common/src/controller_choice.rs` has no galvo entry.
- `crates/beambench-discovery/src/lib.rs` and
  `crates/beambench-service/src/ops/discovery.rs` carry a fixture galvo
  candidate and a placeholder profile (110 x 110 mm, 12000 mm/min).
- `galvo_capabilities()` in `crates/beambench-service/src/runtime.rs` returns
  an all-false set, and the galvo handle reports tier Unavailable with
  Emulated evidence.

None of this is a driver. It is scaffolding that keeps the type system
honest.

## Gap Map

| Area | Files and crates | What a galvo target needs |
| --- | --- | --- |
| Job model | `crates/beambench-planner/src/plan.rs` | `PlanSegment` carries speed and power only. Galvo needs per-segment frequency, pulse width, source, and timing. Jumps replace travel moves. |
| Planner | `crates/beambench-planner/src/builder.rs`, `ramp.rs`, `scanline.rs`, `fill_raster.rs`, `optimize/` | No overscan, no ramping, no acceleration lead-in. Fills become hatch lines marked as vectors. Images may need a dot-with-dwell mode instead of swept scanlines. Path order still matters but jump cost is near zero. Jump, mark, polygon and laser on/off delays are new. |
| Duration estimate | `crates/beambench-planner/src/stats.rs` | The acceleration model does not apply. Time is mark length over speed plus per-jump and per-corner delays. |
| Layer settings | `crates/beambench-core/src/layer.rs` (`CutEntry`, raster and vector settings), `material.rs` | Add frequency (kHz), pulse width (ns), source (fiber or diode), and optional timing overrides. Passes, line interval, crosshatch and angle already exist. Saved projects need defaults so older files still load. |
| Machine profile | `crates/beambench-core/src/machine_profile.rs` | Many fields are G-code specific (S value, baud rate, header G-code). A galvo profile needs field size, centre origin, axis swap and flip, lens correction, default delays, pointer offset, and a list of sources with limits (power, frequency range, allowed pulse widths). `MachineConnectionPreference` has only Serial and Network. |
| Presets | `docs/machine-presets.md` and the preset catalog | A G3 Ultra preset is only safe after hardware confirms the values. |
| Units | `tauri-app/src/utils/speedUnits.ts`, `lengthUnits.ts`, layer and material panels | Storage is mm/min everywhere. 15000 mm/s is 900000 mm/min, which fits, but steppers, sliders, validation limits and material presets assume gantry ranges. Galvo profiles should display mm/s. |
| Preview | `crates/beambench-preview/src/distill.rs`, `tauri-app/src/canvas/previewTimeline.ts` | Hatch-based fills and a time model without acceleration. Colour by source would help the user see which laser fires. |
| Compiler | new modules in `crates/beambench-galvo` | Turn the plan into a bounded command list: set parameters, jump, mark, delay, port write, end. Quantize once onto the 16-bit field, apply correction if the host must, reject anything outside the field. |
| Transport | new `usb.rs` and `transport.rs` in `crates/beambench-galvo`, `nusb` (already a workspace dependency) | Direct USB bulk transfers, endpoint validation, stable device selection by port chain, no serial probing. |
| Runtime and stop | new `crates/beambench-service/src/galvo_runtime.rs`, `emergency_stop` and `cancel_job` in `ops/machine.rs`, `job_lifecycle.rs` | Tick-staged list transfer so stop stays reachable. Stop, source off, port clear, then verified idle. Recovery state on ambiguity. |
| Capabilities | `DeviceCapabilities` in `crates/beambench-common/src/machine.rs` | No home, no jog, no origin. New notions: pointer framing versus laser framing, source selection. `MachineStatus` is gantry shaped (feed, spindle, overrides). |
| Discovery and connect | `crates/beambench-discovery`, `ops/discovery.rs`, `ops/controller_choice.rs` | Explicit choice only, USB identity plus a read-only board reply before Ready. Never part of the serial sweep. |
| Desktop UI | `tauri-app/src/types/machine.ts`, `components/machine/` (`LaserPanel`, `MovePanel`, `JobControlPanel`, `MachineProfileDialog`), `components/properties/LayerSettingsPanel.tsx`, `SubLayerStack.tsx`, all 23 locale files | Hide gantry controls, add source and MOPA fields, add a clear source indicator, galvo profile editing. |
| API and CLI | `crates/beambench-api/src/routes/machine.rs`, `crates/beambench-cli/src/main.rs` | USB discovery and connect routes already exist for Lihuiyu and can be extended. |
| Diagnostics | `ops/feedback.rs`, `ops/system_diagnostics.rs` | Report USB identity, endpoints, bound OS driver, and a sanitized command transcript. |
| Documents | `controller-compatibility.md`, `controller-detection-matrix.md`, `THIRD_PARTY_NOTICES.md`, `CHANGELOG.md` | Update only when something ships. |
| Linux packaging | `docs/testing/linux-packaging-incidents.md` | `nusb` adds no bundled library, but USB device permissions (a udev rule) are a packaging change and must follow that document. |

## What Can Be Reused

- **Direct USB handling.** `crates/beambench-lihuiyu/src/usb.rs`: `nusb`
  enumeration, selection by bus and port chain, interface claim, endpoint
  validation, and errors that name the bound OS driver.
- **A swappable I/O trait.** `LihuiyuUsbIo` in
  `crates/beambench-lihuiyu/src/transport.rs` lets the same runtime drive
  real USB or a virtual device. A galvo crate should copy the shape.
- **Tick-staged transfers.** `advance_transfer` and `abort_transfer` in
  `crates/beambench-service/src/lihuiyu_runtime.rs`, and the staged upload in
  `ruida_runtime.rs`, keep stop, cancel and status reachable between bounded
  steps. Galvo list packets fit this model directly.
- **Virtual controllers with fault injection.** `virtual_controller.rs` in
  both crates: rejected packets, failed reads and writes, short writes,
  forced status. A virtual galvo board should model list execution, the
  output port, source state and laser gate so tests can assert "laser off".
- **Recovery rules.** Never blindly retry an ambiguous packet, keep "output
  may be active" after a lost acknowledgement, and require reconnection.
- **Emergency stop tests.** The existing tests that prove stop reaches a job
  mid-transfer and does not deadlock against the tick loop are the template.
- **Identity and tier plumbing.** `ControllerProductTier`,
  `ControllerEvidenceState`, the explicit Experimental selection, and the
  Ruida target registry pattern in `crates/beambench-ruida/src/target.rs`.
- **Hatch settings.** Line interval, crosshatch, angle and passes already
  exist on fill layers.

## Decision

**Conditional go.**

- **Go now** on board-independent groundwork and on evidence capture. This
  work is useful whichever board the machine turns out to have.
- **No-go for now** on a G3 Ultra wire driver, a G3 Ultra preset, or any
  public statement of galvo support. The board is unconfirmed and, if it is
  BSL as expected, there is no reference to implement from.
- **Decide again at the identity gate** (Phase 2). If the board is a JCZ LMC
  type, proceed with a clean implementation from the MIT reference. If it is
  BSL, start a bounded observation study and be prepared for it to end in
  no-go.

A JCZ LMC backend could also be built without hardware, because a reference
exists. It would help other galvo owners but could not be tested on the
owner's machine if that machine is BSL. An untested fiber driver should stay
Emulated and unavailable in the product until someone reports from real
hardware. That is a separate product decision for the owner.

## Phased Plan

Sizes are rough. "Lihuiyu sized" means comparable to the existing Lihuiyu
adapter and its service runtime (about 5000 lines of Rust with tests).

### Phase 0: USB identity capture (small, before arrival)

- Add a read-only USB listing to the bug report diagnostics for
  vendor-specific devices matching `04b4:1004`, `04b4:8613`, `9588:9899` and
  `9588:9980`: IDs, manufacturer and product strings, endpoints, bound
  driver. Enumeration only. No packet is sent.
- Optional, needs the owner's approval: download the GLASER installer from
  Gweike and read (not run) its driver information files for USB IDs.

Gate: the report shows the board's identity without opening the device.

### Phase 1: board-independent foundations (medium to large, before arrival)

Rust only, no user interface, nothing connectable.

- Galvo fields on layers and machine profiles, with defaults that keep
  existing projects loading unchanged.
- A galvo plan mode in the planner: hatch fills, no overscan or ramping,
  delay-based time estimate.
- A neutral command list in `crates/beambench-galvo` (set parameters, jump,
  mark, delay, port, end) and a compiler from the plan, with bounds checks.
- A virtual galvo board that executes that list and records laser gate,
  source and port state, replacing the current fixture.
- Golden tests: deterministic output, field bounds, laser-off at every list
  end, zero-output framing.

Gate: all tests pass, existing gantry behavior is unchanged, and the product
still shows galvo as unavailable.

### Phase 2: arrival capture and identity gate (small, needs the machine)

- The owner completes the checklist below with the official software only.
- Decide the branch: JCZ LMC, BSL, or something else.

Gate: board family known, USB identity recorded, safety behaviors recorded.

### Phase 3A: JCZ LMC backend (Lihuiyu sized, only if the board is JCZ)

- Clean Rust implementation of framing, identity, initialization, list
  transfer, status and stop from the MIT reference, against a virtual LMC
  board with golden vectors.

### Phase 3B: BSL observation study (size unknown, only if the board is BSL)

- Record USB traffic between the official software and the machine for a
  short, fixed script: connect, read status, pointer frame, one small
  low-power mark per source on scrap, stop mid-job, disconnect.
- Compare against the JCZ layout. Write down only what the captures prove.
- Time box it. Stop at any licensing stop condition listed above.

Gate for either branch: read-only identity and status work on the real
machine, and the virtual board reproduces the recorded behavior.

### Phase 4: hardware validation ladder (medium, needs the machine)

Each step is a separate session with the owner present, lid closed.

1. Read-only identity and status. Nothing else.
2. Stop and disconnect behavior with no job running.
3. Pointer framing, only after the framing light is proven non-burning.
4. Diode source: one small low-power mark on scrap. Test stop mid-job.
5. Fiber source: one small low-power mark on scrap metal. Test stop mid-job.
6. Frequency and pulse width changes within the source's documented limits.
7. Hatch fill, then image engraving.
8. Geometry check: a measured square and circle across the field.

Gate: every exposed action has a recorded success path, a bounded failure
path, and a verified laser-off rule.

### Phase 5: product exposure (medium)

- Explicit "Experimental" galvo choice, galvo profile and layer fields in the
  desktop app, 23 locales, API and CLI, diagnostics.
- Update `controller-compatibility.md`, `controller-detection-matrix.md`,
  `THIRD_PARTY_NOTICES.md` and `CHANGELOG.md`.
- Name the exact machine, board, firmware and tested capabilities. No
  general galvo claim.

### Later, each with its own plan

Rotary, conveyor, autofocus and Z column, built-in camera, Wi-Fi, relief
engraving, colour marking presets.

## Before The Machine Arrives

Can be built now:

- Phase 0 identity capture and Phase 1 foundations;
- the virtual galvo board and its stop and laser-off tests;
- mm/s display and input ranges for galvo profiles (design and tests);
- this document's checklist, turned into a printable page if wanted.

Must wait for the machine:

- which board it is and how it identifies;
- any wire-level driver work for BSL;
- the source switching mechanism and the framing light;
- lens correction values and where they live;
- MOPA limits, timing delays and every default in a G3 Ultra preset;
- stop, lid and USB-loss behavior;
- every hardware validation step and any public support claim.

## When The Machine Arrives: Capture Checklist

For the owner. No developer knowledge needed. Do these before installing any
third-party driver and before any firmware update.

**1. Photograph**

- the outside of the box label and the nameplate on the machine (model,
  serial number, wattage, date);
- every warning and laser class sticker;
- the back panel with all ports and switches;
- the stop button, key switch and lid, if it has them;
- the printed papers in the box, including any test or calibration sheet;
- the first screen of the official software's device or "About" page.

Do not open any cover that is screwed shut. If the manual shows a
user-serviceable panel with the control board visible, a photo of the
board's printed labels helps. Unplug the machine first.

**2. Keep the USB stick**

- Before installing anything, copy the entire USB stick into a new folder on
  your computer and name it `G3-Ultra-USB-original`. Do not edit it. The
  manual asks for this backup too: the stick appears to hold your machine's
  factory calibration.
- The files that matter most: anything ending in `.cor`, `.cfg` or `.ini`,
  any folder named `driver`, `config`, `PARAM` or `plug`, the manuals, and
  any test files.
- These files stay on your computer. Do not post them publicly or put them
  in the project.

**3. Copy these identifiers into a note**

- model number and serial number from the nameplate;
- official software name and version;
- firmware or board version shown in the official software;
- the USB identity, taken twice: once right after plugging in and switching
  on with the official software closed, and once with the official software
  open and connected. On a Mac: Apple menu, About This Mac, More Info, System
  Report, USB, then click the laser's entry and copy Vendor ID, Product ID,
  Manufacturer and Serial Number. Or plug the machine in and ask Claude to
  read the USB list for you.

**4. Screenshot the official software**

- every tab of its device or machine settings;
- the laser source settings (frequency range, pulse width choices);
- the screen where you choose fiber or diode;
- the framing or preview settings;
- the settings used for your first successful test job on each laser.

**5. Note these safety behaviors (yes or no)**

- Find the red emergency stop on the control box. Is there also a key
  switch?
- When you lift the cover during a job, does the laser stop?
- During framing ("Preview" and "Red light outline" in the official
  software), is the light red, blue, or both? Is it dim like a pointer?
- During framing only (never while burning), unplug the USB cable. Does the
  light stop moving?
- After pressing Stop in the official software, does the machine stop at
  once?

**6. Save a baseline**

- Run the manufacturer's first test job on each laser, exactly as the manual
  describes, with the lid closed.
- Keep the test file, a screenshot of the settings and a photo of the result.

## Open Questions Only The Machine Can Answer

1. What is the USB identity before and after the official software connects?
   Does the ID change, which would mean the host loads firmware?
2. Is the board BSL, JCZ, or something else, and is there a second
   controller for Wi-Fi, autofocus, camera or conveyor?
3. Does the command layout resemble the JCZ 12-byte list format?
4. What exactly switches between fiber and diode, and what prevents both
   from firing?
5. Which light does framing use (red indicator, blue light, or a laser
   source at low power), and which output controls it?
6. Where does lens correction live, and in what form?
7. Which MOPA source is fitted and which frequency and pulse width pairs does
   it allow?
8. What happens to a running job when USB is lost, the lid opens, or the app
   closes?
9. Can Beam Bench and the official software share the machine on Windows
   without swapping drivers each time?

## Sources

All accessed 2026-12-01.

- Gweike, [G3 product page](https://www.gweikecloud.com/products/g3)
  (variants including G3 Ultra, wavelengths, field, speed, software,
  connection).
- Gweike, [software and manuals page](https://www.gweikecloud.com/pages/gweikecloud-documentation)
  (GLASER downloads, G3 manuals, the G2 Cypress driver).
- Gweike, [G3 third-party control guide](https://api.gweikecloud.com/static/service/G3-Lightburn-User-Manual.pdf),
  file dated 2025-12-09 (device type, work area, laser type switching, MOPA
  settings, galvo direction, framing and focus lights).
- Gweike, [G3 user manual](https://api.gweikecloud.com/static/service/G3-User-Manual.pdf),
  file dated 2026-01-13, 223 MB, image-only pages. Read for this decision:
  accessory list, product structure, operation, software installation, main
  interface, flat engraving, embossed mode selection, both parameter tables
  (including "For G3 Pro/G3 Ultra"), specifications and safety guidelines.
  The rotary, conveyor, batch and maintenance chapters were not read.
- MeerK40t, [galvo module at commit `76106c5`](https://github.com/meerk40t/meerk40t/tree/76106c5bc54e4a33c9248e9916a0e3009b5bbf5d/meerk40t/balormk),
  MIT license (JCZ LMC USB identity, packet layout, initialization, source
  parameters, pointer, stop, clone-board loading).
- MeerK40t forum, ["Help using new fiber galvo laser"](https://forum.makerforums.info/t/help-using-new-fiber-galvo-laser/94576),
  2025-12-31 to 2026-01-06 (USB descriptor of a Gweike G2, maintainer
  statements on board support).
- Third-party application documentation:
  [galvo driver installation](https://docs.lightburnsoftware.com/2.1/Guides/GalvoDriverInstallation/),
  [adding a galvo laser](https://docs.lightburnsoftware.com/latest/GetStarted/AddGalvo/),
  and its [2024-09-25 release notes](https://lightburnsoftware.com/blogs/news/lightburn-1-7-00)
  (how to tell JCZ from BSL boards, the Gweike G2 Pro example, configuration
  and correction file names, first BSL support).
- Board vendor, [product site](https://www.bslapp.net/) and
  [SDK page](https://www.bslapp.net/laser-software-sdk/) (proprietary SDK,
  license model, platforms).

Related decisions: [`ruida-feasibility.md`](ruida-feasibility.md),
[`lihuiyu-feasibility.md`](lihuiyu-feasibility.md),
[`controller-detection-matrix.md`](controller-detection-matrix.md).
