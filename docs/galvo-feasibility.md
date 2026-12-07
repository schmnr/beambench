# Galvo Feasibility Decision

Status: **A JCZ LMC backend is built and selectable as Experimental. It has
only been run against a virtual board, never on a physical machine, so that
owners of those machines can test it. The Gweike G3 Ultra driver waits for
the machine and a confirmed path through BSL board authentication. BSL-family
USB discovery and standard descriptor inspection are implemented. The real
machine's status and marking protocol are still unverified.**

Update, 2026-12-02: Phases 0, 1 and 2 of the plan below are built. The owner
kept all eight first-use safeguards. The user-facing description is in
[controller compatibility](controller-compatibility.md#jcz-galvo-notes). The
rest of this document is the decision record as written before the build and
describes the code as it was then.

First board family: **JCZ LMC (EZCAD2-style) direct-USB boards, `9588:9899`**

Owner's machine: **Gweike G3 Ultra, 60 W MOPA fiber (1064 nm) plus 40 W diode
(450 nm), galvo head, 170 or 175 mm square field (Gweike's own documents
disagree)**

Controller in the owner's machine: **a BSL-family direct-USB galvo board,
`04b4:1004`, not a JCZ LMC board. Gweike's own shipped software logs show
this for the G3 line. The Ultra variant is not distinguished in them.**

Hardware evidence: **not yet collected for any galvo board.**

Research dates: **2026-12-01, revised the same day after the owner's
decisions and after Gweike's public software and driver packages were
read**

## Short Version

- The owner decided to build galvo support for other boards too, starting
  with the JCZ LMC family. That family has an MIT-licensed reference, so a
  backend can be written and tested against a virtual board now.
- The owner has no JCZ machine, so the JCZ backend ships visible and
  labelled Experimental. Hiding it would mean nobody could test it. Here
  Experimental means: built from a reference and a simulator, not yet run on
  a real machine. See
  [Validating The JCZ Backend](#validating-the-jcz-backend-without-a-machine)
  and the proposed
  [first-use safeguards](#first-use-safeguards-for-a-fiber-source).
- The owner's G3 Ultra is not a JCZ machine. Logs shipped inside Gweike's
  own G3 software show it opening a `04b4:1004` device, and the software
  identifies itself as the BSL board vendor's product under a Gweike skin.
  The manual and Gweike's third-party control guide agree.
- Those logs also show a licensing and crypto check on the board at every
  connect. That is first-party support for the authentication gate the
  community library reports.
- BSL boards are a harder case. A community library for one BSL board was
  published in September 2026. It shows that the board refuses to emit
  anything until an authentication chip is satisfied. Getting past that is a
  legal review point, not an engineering task.
- So the JCZ work helps other owners first. The G3 Ultra itself still needs
  the machine on the bench and an owner decision on BSL.

## Scope

In scope for this decision:

- which galvo board families are worth supporting and in what order;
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
| **[G3 package]** | Read from plain-text files in Gweike's public G3 software or driver package. Evidence for the G3 line, not specifically the Ultra |
| **[Sibling]** | Observed on another Gweike galvo model, not on a G3 |
| **[JCZ reference]** | Documented for JCZ LMC boards only. Not known to apply to the G3 Ultra |
| **[BSL community]** | Reported by a community library tested on one BSL board that is not a Gweike machine |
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
- Gweike's driver package is a stock bundle from the USB chip's maker: a
  generic USB driver dated 2015 plus a USB-serial driver. Its driver
  information file binds `04b4:1004` (described as an FX2LP sample device)
  and `04b4:8613` (described as an FX2LP device with no EEPROM). No `9588:`
  identity appears anywhere in it. **[G3 package]**
- The G3 software package ships the vendor's own runtime logs, dated May
  2026 and written from a folder named `G3`. They show the software opening
  a `vid_04b4&pid_1004` USB device through that generic driver, then
  reporting `board type:1000`. Other runs report `board type:2000`. What the
  two board types mean is unknown. **[G3 package]**
- The software is the board vendor's product under a Gweike skin. The logs
  print an SDK version string (`LCS2.1.8558`), the updater settings point at
  a host whose name begins `bsl-autoupdate`, and the resources sit under an
  `OEM/GWK` folder. **[G3 package]**
- The logs record a transport type per device. Type 1 is the USB case.
  Type 100 appears with an empty USB path, and every device record carries
  IP address fields, so the software also has a network path. Whether the G3
  uses it is unknown. **[G3 package]**
- The camera is a standard USB video device (`0c45:636d`), separate from the
  board. **[G3 package]**
- Conclusion: the G3 line uses a BSL-family board that appears as
  `04b4:1004`. This is now direct evidence from Gweike's own package, no
  longer an inference. That the Ultra variant is the same is still an
  inference, though one manual and one software package cover all variants.
  **[Inferred]** for the Ultra only.
- The driver also binds the unprogrammed-chip identity `04b4:8613`. If the
  machine ever shows that ID, the board's USB chip is waiting for the host to
  load firmware. Whether that happens on this machine is unknown.
  **[Inferred]**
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

- The MeerK40t maintainers say their galvo module covers JCZ boards only,
  that similar hardware underneath would not be enough on its own, and that
  support would need a machine plus USB traffic observation. A request for
  BSL support has been open in their tracker since January 2026.
  **[Sibling]**
- A community library for one BSL board model (`gamerpaddy/CtrlBSL`, Rust
  and Python, published September 2026, marked work in progress by its
  author) reports the following. **[BSL community]**
  - The board is `04b4:1004`. On Windows the library talks through the
    Cypress driver the vendor software already installs. On Linux it uses
    plain USB access. macOS is untested.
  - **The board carries an authentication chip and emits nothing until a
    host handshake succeeds.** The library gets past this by replaying a
    recorded exchange.
  - Coordinates are 16-bit with the field centre at `0x8000`, as on JCZ.
  - Fiber power is an 8-bit word, and MOPA pulse width is sent in
    nanoseconds. Its author had no MOPA source to confirm the optical result.
  - The red pointer is a flag in the job header.
  - Laser output levels latch. They persist after a plain reset, after a
    hard kill of the host program, and after the USB cable is pulled.
  - The emergency stop line is hardware only. The host can neither read nor
    assert it.
  - The lens correction file format was not recovered.
  - The opcode numbers differ from the JCZ list, so a JCZ backend would not
    drive this board.
- That library's notes refer to names from inside the vendor's program
  files, so part of its knowledge appears to come from inspecting vendor
  binaries, not only from watching USB traffic. **[Inferred]**
- The board vendor sells a software development kit under a paid one-time
  license, listed for Windows. It is proprietary. **[Sibling]**
- Gweike's own G3 logs show a licensing check at connect. Immediately after
  the device is opened, a component the logs call `LmCrypto` reads a version,
  an ID, a crypto result, function, custom and level fields, and three trial
  fields (a date, a key and a registration count). **[G3 package]**
- So the board in the G3 line carries licensing and crypto state that the
  vendor software checks before use. This is first-party evidence
  consistent with the community library's authentication gate. It
  strengthens the stop condition. It is not a way around it.
- Whether the G3 Ultra's board otherwise behaves like the one that library
  was tested on is unknown. **[Inferred]**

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
- The software package's change log (versions 2.0.63 to 2.0.65) mentions
  autofocus, a laser on and off delay option moved into settings, and saving
  and reading parameters. So on and off delays are user-visible settings on
  this machine. **[G3 package]**
- The parameter files in the package are scrambled, not plain text. They
  were not decoded, so no power, frequency or pulse width limits come from
  the package. **[G3 package]**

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
  setup. It also tells the user to back that stick up. **[Ultra]**
- **The calibration lives on the machine.** The G3 logs show the software
  reading eight files from the device at connect: three camera calibration
  files, two lens correction files of 65,304 bytes each (`lcsparam.cor` and
  `lcsparam_red.cor`), and three parameter files. The marking log then
  points the galvo at `lcsparam.cor` with a use-correction flag set.
  **[G3 package]**
- There are two correction and parameter sets, the second with "red" in its
  name. What the second set is for is not stated in the logs and is not
  interpreted here.
- A nine-point correction routine is logged, with per-point tables indexed
  0 to 80, which is a 9 x 9 grid. **[G3 package]**
- This explains why the third-party guide can skip the configuration
  import: the correction does not have to come from the user's computer.
  Whether the board applies it by itself, or the host must fetch and send it
  each time, is unknown. **[Inferred]**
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
- **That stop condition is already met for BSL boards.** The community
  library shows an authentication chip gating all output, and it passes the
  gate by replaying a recorded exchange. The Ruida decision drew its line
  between an interoperability transform and an access-control bypass. A
  replayed authentication exchange is on the wrong side of that line until
  the owner, with legal advice if wanted, decides otherwise. No BSL driver
  work starts before that decision.
- Gweike's own software logs now show the same thing from the first-party
  side: a licensing and crypto check on the board at connect. The decision
  the owner is asked for is therefore not hypothetical.
- Reading plain-text files that a maker ships in a public package (driver
  information files, logs, change logs) is observation. Decoding the
  scrambled parameter files in that package would be the same kind of step
  as taking the program apart, and is not done. No file from either package
  is added to the repository.
- The community BSL library is published under a very permissive license,
  but license alone does not settle it. Because of the authentication replay
  and its apparent use of vendor program internals, treat it as evidence
  about how the board behaves. Do not port its code or its recorded
  authentication frames into Beam Bench.
- JCZ clone boards that need firmware loaded at power-up are out of scope.
  Beam Bench detects them, explains why it cannot connect, and never ships
  or loads a firmware payload.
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
   list, the laser may keep firing until the list ends. On the one BSL board
   with public measurements, output levels stay latched even after the USB
   cable is pulled. A stop that depends only on the app is not a stop.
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
   WinUSB driver. JCZ vendor software needs its own driver and BSL vendor
   software needs the Cypress driver. Switching one may break the other
   until it is switched back, unless Beam Bench adds a backend that talks
   through the vendor's driver. macOS needs no driver.
10. **Thin references.** The JCZ reference is mature but is itself the
    product of observation, with fields its authors mark as unknown. The BSL
    library is one author, one board, months old. Neither is a
    specification. Golden vectors prove agreement with the reference, not
    with every board revision.
11. **A driver nobody has run.** The JCZ backend will be written by a team
    with no JCZ machine, and it will be selectable. Until owners report,
    every safety property is proven only against our own virtual board. The
    first-use safeguards below exist for this reason.
12. **Effort with no result.** The BSL question can end in "not possible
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

- **JCZ LMC backend: go, shipped as Experimental.** The owner decided to
  support galvo boards beyond the G3 Ultra, starting with this family. It no
  longer depends on what board the G3 Ultra turns out to have. It is built
  against a virtual LMC board with golden vectors and is then selectable in
  the product as **Experimental**, the status word
  [`controller-compatibility.md`](controller-compatibility.md) already uses
  for adapters that have passed their software, protocol and
  virtual-controller tests while real-world compatibility is still being
  built from user reports.
- **What Experimental means for this backend, stated plainly wherever it is
  shown:** built from a public reference and a simulator, and not yet run on
  a real machine by the Beam Bench project. In the data model this is tier
  Experimental with Emulated evidence, the same pair the Ruida and Lihuiyu
  rows started with.
- **Board-independent foundations and USB identity capture: go.** Every
  galvo family needs them.
- **BSL (the G3 Ultra's likely board): wait.** It needs the machine, and it
  needs the owner's decision on the authentication gate before any driver
  work. It may end in no-go.
- **No machine preset and no "supported" claim** for any galvo machine until
  its evidence gate is passed. See
  [From Experimental To Supported](#from-experimental-to-supported).

## Phased Plan

Sizes are rough. "Lihuiyu sized" means comparable to the existing Lihuiyu
adapter and its service runtime (about 5000 lines of Rust with tests).
Phases 0 to 2 need no hardware. Phase 3 needs owners of JCZ machines.
Phases 4 and 5 need the owner's machine. Phases 3 and 4 do not depend on
each other.

### Phase 0: USB identity capture (small, now)

- Add a read-only USB listing to the bug report diagnostics for
  vendor-specific devices matching `04b4:1004`, `04b4:8613`, `9588:9899` and
  `9588:9980`: IDs, manufacturer and product strings, device and interface
  class codes, USB port, and the bound driver where the operating system
  reports it. Enumeration only. The device is not opened and no packet is
  sent. Endpoint addresses are left out because reading them needs an open
  device; a backend checks them when the user connects on purpose. The USB
  serial number is left out because it identifies one physical unit.
- Done on 2026-12-01 with the owner's approval: Gweike's public driver and
  G3 software packages were downloaded and only their plain-text files were
  read. Nothing was run. The findings are marked **[G3 package]** above.

Gate: the report shows a galvo board's identity without opening the device.
This is also the first thing a community tester will be asked to send.

### Phase 1: board-independent foundations (medium to large, now)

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

Gate: all tests pass, existing gantry behavior is unchanged, and no galvo
choice is offered yet because there is nothing behind it.

### Phase 2: JCZ LMC backend, shipped as Experimental (Lihuiyu sized plus a small product surface, now)

Follows Phase 1 directly. No machine needed.

- Clean Rust implementation from the pinned MIT reference: USB identity
  check (`9588:9899`, expected endpoints), read-only serial and version
  read, initialization, lens correction table upload from the user's own
  `.cor` file, list packing and transfer, status, pause, resume and stop.
- Fiber and PWM source modes, pointer framing through a configurable output
  bit, MOPA pulse width limited to the reference's allowed values.
- A virtual LMC board with fault injection, and golden vectors generated
  from the reference for a fixed set of jobs: a framed rectangle, a marked
  rectangle, a hatch fill, a stop mid-list, a lost reply.
- Tick-staged list transfer so stop stays reachable between packets.
- Clone boards (`9588:9980`) are detected and refused with a plain
  explanation. No firmware payload, loader table or vendor driver file is
  added, read or loaded.
- Extend the MeerK40t entry in `THIRD_PARTY_NOTICES.md` to name the galvo
  module.
- The first-use safeguards the owner accepts, plus the minimum desktop,
  API and CLI surface needed to select, connect, frame, run and stop, with
  strings in all 23 locales.
- Add a JCZ row to `controller-compatibility.md` and
  `controller-detection-matrix.md`, and a `CHANGELOG.md` entry, all saying
  that physical testing is pending.

Gate: every exposed action passes against the virtual board through the
same service path the product uses, each list ends with the laser off and
the source closed, and the backend is registered as tier Experimental with
Emulated evidence. It then ships selectable as **JCZ galvo
(Experimental)**.

### Phase 3: JCZ owner reports (small code, calendar time, needs owners)

See [Validating The JCZ Backend](#validating-the-jcz-backend-without-a-machine).

Gate: the first reviewed owner report moves evidence from Emulated to
hardware observed for that exact board and source. Fixes found by reports
ship in normal releases. Promotion follows
[From Experimental To Supported](#from-experimental-to-supported).

### Phase 4: G3 Ultra arrival capture and identity gate (small, needs the machine)

- The owner completes the checklist below with the official software only.
- Record which board family it is.

Gate: board family known, USB identity recorded, safety behaviors recorded.
If the board is a JCZ LMC after all, the owner's machine joins Phase 3 as a
tester and Phase 5 is skipped.

### Phase 5: BSL decision, then observation study (size unknown, gated twice)

Starts only when both are true: the machine is on the bench, and the owner
has decided how to treat the authentication gate.

- First check, read-only: does the G3 Ultra's board show the same gate?
- If the owner's decision allows work to continue: record USB traffic
  between the official software and the machine for a short, fixed script
  (connect, read status, pointer frame, one small low-power mark per source
  on scrap, stop mid-job, disconnect). Write down only what the captures
  prove.
- Time box it. Stop at any licensing stop condition.

Gate: read-only identity and status work on the real machine, and the
virtual board reproduces the recorded behavior. Otherwise record no-go and
stop.

### Phase 6: hardware validation ladder (medium per board family)

The same ladder applies to a JCZ owner testing the Experimental backend and
to the project owner's machine. The operator is present throughout and any
cover is closed.

1. Read-only identity and status. Nothing else.
2. Stop and disconnect behavior with no job running.
3. Pointer framing, only after the framing light is proven non-burning.
4. First source: one small low-power mark on scrap. Test stop mid-job.
5. Second source, where the machine has one: the same.
6. Frequency and pulse width changes within the source's documented limits.
7. Hatch fill, then image engraving.
8. Geometry check: a measured square and circle across the field.

Gate: every exposed action has a recorded success path, a bounded failure
path, and a verified laser-off rule.

### Phase 7: wider product surface (medium)

Phase 2 ships the minimum needed to test. This phase adds the rest as
reports come in.

- Full galvo profile editing, source and MOPA fields in the layer and
  material panels, a clear source indicator, galvo-aware preview.
- Machine presets, each with its own evidence record under
  `docs/machines/`.
- Name the exact machine, board, firmware and tested capabilities in every
  compatibility statement. No general galvo claim.

### Later, each with its own plan

Rotary, conveyor, autofocus and Z column, built-in camera, Wi-Fi, relief
engraving, colour marking presets.

## Validating The JCZ Backend Without A Machine

The owner has no JCZ machine, so real-world evidence has to come from
owners. That is why the backend is visible: a choice nobody can see cannot
be tested. Testers come from normal users and from the project's community
group at <https://www.facebook.com/groups/beambench>.

**Who it is for.** Someone who owns a machine whose stock software is
EZCAD2, has run it successfully with that software, and still has the
machine's original USB stick with its correction file.

**How a first session goes.** Any user can do this without asking first.

1. Choose **JCZ galvo (Experimental)** and connect. Beam Bench reads the
   board's identity and status. Nothing else is sent.
2. Frame with the pointer, with the laser source switched off at the
   machine where the machine allows it. Check the rectangle's size and
   orientation against the preview, and press Stop while it runs.
3. Mark one small shape on scrap at low power. Stop a longer mark part way.
4. Run a small fill, then change frequency, and pulse width where fitted.
5. Choose **Share machine test results** and describe what happened. Add a
   bug report from the same session (**Help > Report a Bug...**), because
   the test report leaves out device details and the bug report's
   diagnostics carry them.

**What a report must contain.** This follows the owner validation checks in
[`machine-presets.md`](machine-presets.md), with galvo rows in place of
jogging and homing.

- machine maker and model, laser source type and wattage, lens or field
  size, and any modifications;
- the stock software name and version, and the board name shown by the
  operating system;
- Beam Bench version, the test report (it carries the active profile), and
  a bug report from that session (its diagnostics carry the USB identity
  and the board's version replies);
- Pass, Fail, Not run or Not applicable for each of: connect and reconnect,
  pointer frame with the laser off, small vector mark, small fill or image,
  pause and resume, stop mid-job, behavior when the app is closed during
  framing;
- measured size of the framed or marked rectangle, and a photo of any mark
  next to a ruler;
- anything unexpected: a flash, a mark where none was expected, a pointer
  that did not light, a wrong orientation.

Correction files and other vendor files are never requested for the
repository. The owner keeps them. Failures stay visible in the evidence
record until resolved.

## First-Use Safeguards For A Fiber Source

A galvo fiber source is less forgiving than the gantry machines the other
Experimental adapters drive: the beam is invisible, the mirrors are
instant, and the board runs lists on its own. The backend is visible, so
the protection has to be in the product, not in obscurity. These are
proposals for the owner to accept or trim. None of them hides the feature.

| # | Safeguard | What it does | Cost to the user |
| --- | --- | --- | --- |
| 1 | Read-only identity first | Nothing that can move mirrors or enable a source is sent until the board answers identity and status as a JCZ LMC board | None |
| 2 | Working stop | Stop is reachable between every transfer step, is sent even if status reads fail, and is followed by an explicit source-off. If the result is unclear, the app says the laser may still be active and points to the machine's own stop | None |
| 3 | Bounds and limits | A job outside the field, or with a frequency or pulse width outside the profile's stated source limits, is refused before anything is sent | None |
| 4 | Conservative defaults | New galvo layers start at low power (suggested 10 %), one pass, moderate speed. Nothing is inherited from gantry presets | A tester raises power on purpose |
| 5 | One-time acknowledgement | Before the first connect to a given board, one dialog: this adapter has not been run on a real machine by the project, wear eyewear for your source, keep the hardware stop in reach. Shown once per board, not per session | One click, once |
| 6 | Dry run before marking | Start stays disabled for a given board until one pointer frame has completed and Stop has been pressed once during framing. This proves orientation, field size and the stop path with no beam | A minute, once per board |
| 7 | First-marks power cap | Until one mark has completed on a given board, job power is capped (suggested 30 %). The cap lifts by itself after the first completed mark | A weak first mark |
| 8 | Clone boards refused | Boards that need host-loaded firmware get a plain explanation and no connection | None |

Recommendation: keep 1 to 4 and 8 in any case, since they cost the user
nothing. Safeguards 5 to 7 are the ones to accept or trim.

**Owner decision, 2026-12-02: keep all eight.** As built:

- The state of 5, 6 and 7 is kept per board in the settings file in the
  operating system's configuration folder. It is not in the app bundle, so an
  app update leaves it alone, and no migration or version change clears it.
- A board is keyed on a hash of the serial number it reports. A board that
  reports none is keyed on its USB port, so another port asks again.
- A reset control clears the state for every board, for lending or reselling
  a machine. Importing or resetting preferences does not touch it, and
  preference files and diagnostics leave it out.
- Safeguard 4 applies to layers added while a galvo board is connected.
  Layers that already exist keep their settings.
- Safeguard 5 is the one exception to the rule that Experimental choices ask
  for no confirmation beyond their label.

One point needs an explicit choice. `controller-compatibility.md` says the
app labels Experimental choices once in the selector and asks for no further
confirmation. Safeguard 5 would be an exception for galvo sources. If the
owner prefers to keep that rule without exceptions, drop safeguard 5 and
put its wording in the selector label and the connection panel instead.

## From Experimental To Supported

The evidence steps mirror the levels in
[`machine-presets.md`](machine-presets.md), where a reviewed owner report
counts as physical-device evidence and the maintainer does not need to own
the machine.

| Step | Adapter status | What it takes |
| --- | --- | --- |
| Ships | Experimental, Emulated evidence | Phase 2 gate: software, protocol and virtual-board tests pass |
| First reviewed report | Experimental, hardware observed | One complete owner report as described above. The compatibility row names the exact board, source and operations reported |
| Community-tested presets | Experimental | A machine preset can be marked Community-tested from a reviewed report for that exact model. As `machine-presets.md` states, that does not by itself lift the adapter's Experimental status |
| Supported | Supported | Reviewed reports from more than one machine or board revision, together covering every row in the report list above with a pass, including stop mid-job and behavior on app close; no open safety failure in the evidence record; and at least one release shipped after the last protocol-level fix without a new one being reported |

A reviewed report means the owner has read it, it includes the session's
test report and bug report and stated results for each check, and its scope has been
written into the evidence record. Supported is claimed only for the board,
sources and operations the reports cover. CO2 and UV sources on the same
board stay Experimental until someone reports on them. The same rule the
RDC6445G plan sets applies here: one tester completing one job is not
enough.

## Who This Helps: Machine Families By Board

Marks in this table: **Confirmed** means a maker document read for this
decision states it. **Inferred** means it follows from weaker evidence. The
stock software is the practical test: EZCAD2 means a JCZ LMC board, EZCAD3
means a JCZ DLC board, SeaCAD, BslCAD or a rebrand of them means BSL.

| Machine family | Board family | Evidence | Mark |
| --- | --- | --- | --- |
| ComMarker B4 | JCZ LMC | Maker's manual (2024): board appears as USBLMCV2 or USBLMCV4 and then as a BJJCZ device, stock software EZCAD2, JCZ correction file | Confirmed |
| ComMarker B6 | JCZ LMC | Mirror copies of the maker's manual describe an EZCAD folder and a JCZ correction file. Not read directly | Inferred |
| ComMarker Omni 1 (UV) | JCZ LMC | Maker's manual (2025): board appears as USBLMCV2 or USBLMCV4 and then as a BJJCZ device, stock software EZCAD2, JCZ correction file | Confirmed |
| ComMarker Omni X and later Omni models | Maker's own board | A retailer comparison says these use a proprietary board. No maker document read | Inferred |
| Monport fiber markers | JCZ, generation not stated | Maker's 50 W manual (2023): controlled by the included EZCad software | Confirmed for EZCAD, LMC inferred |
| OMTech fiber markers (FMM series) | JCZ, generation not stated | Maker's manual (2024): EZCad is the required operating software | Confirmed for EZCAD, LMC inferred |
| Unbranded desktop and split fiber, CO2 and UV markers sold with EZCAD2 | JCZ LMC | The reference project's own description of its coverage, and JCZ's statement that LMC boards are the EZCAD2 line | Inferred |
| The same, where the board is a clone needing host-loaded firmware | JCZ clone | Reference project's clone loader | Inferred, out of scope |
| Gweike G2 Pro | BSL | A third-party application's driver guide names it as a rebranded BSL machine | Confirmed by a third party |
| Gweike G2 | BSL | Owner-posted USB descriptor `04b4:1004 SEA-LASER`, and Gweike's Cypress driver package, which binds that ID | Inferred |
| Gweike G3 line | BSL | Logs shipped in Gweike's own G3 software package show a `04b4:1004` device and the board vendor's SDK. Gweike's manual installs the matching driver | Confirmed by the maker's shipped logs |
| Gweike G3 Ultra specifically | BSL | The same manual and the same software package cover every G3 variant. Nothing read distinguishes the Ultra's board | Inferred |
| Atomstack M4 and its rebrands | BSL | Reseller listing and reviews say it ships with SeaCAD. No maker document read | Inferred |
| Machines whose stock software is SeaCAD, SimpleCAD or BslCAD | BSL | A third-party application's driver guide | Confirmed by a third party |
| LaserPecker LP4 and LP5 | Maker's own G-code controller | Already an Experimental row in `controller-compatibility.md` through the serial adapter, with separate 450 nm and 1064 nm presets | Already available |
| Machines sold with EZCAD3 | JCZ DLC | JCZ: EZCAD3 requires DLC hardware and LMC boards cannot be switched to it | Confirmed |

What this means: the JCZ LMC backend helps owners of EZCAD2-stock markers,
fiber and UV alike, which is the long-established and most widely cloned
family. It does not help Gweike G2 or G3 owners, including the project
owner.

## What Else Can Be Added: Ranked List

Ranked by how soon each could reach users and how many it would help. The
shared groundwork is Phase 0 and Phase 1: galvo layer and profile fields,
the galvo plan mode, the neutral command list, and the virtual board.

### Go now

| # | Family or line | Reason | Reuses |
| --- | --- | --- | --- |
| 1 | **JCZ LMC fiber markers** (EZCAD2 stock: ComMarker B4, Monport, OMTech, many unbranded) | MIT-licensed reference, no authentication step, largest installed base | `nusb` USB layer and tick-staged transfer from the Lihuiyu adapter, virtual controller pattern, recovery rules |

### Go after the shared groundwork

| # | Family or line | Reason | Reuses |
| --- | --- | --- | --- |
| 2 | **MOPA sources on JCZ LMC** | Same board and reference. Adds pulse width from the reference's fixed list of allowed values | All of item 1 |
| 3 | **CO2 and UV sources on JCZ LMC** (for example ComMarker Omni 1) | Same board. The reference covers both, but its authors mark parts of the UV handling as uncertain, so the claim stays narrow | All of item 1, plus the PWM source mode |
| 4 | **JCZ LMC "Lite" boards** (EZCAD2 Lite stock) | Sold as the same family. Whether the wire protocol is identical is not confirmed, so it is selectable only after read-only identity succeeds | All of item 1 |
| 5 | **Open galvo firmware that accepts G-code** and drives XY2-100 scanners | Would ride the existing G-code path almost unchanged. Experimental projects with a tiny user base, so build only if someone asks | Existing GRBL-family adapter, galvo plan mode |

### Wait for a machine

| # | Family or line | Reason | Reuses |
| --- | --- | --- | --- |
| 6 | **JCZ DLC** (EZCAD3 stock) | Newer hardware generation. No open reference found. The vendor offers an SDK for "compatible projects" with no public terms. Needs a machine and traffic observation | Command list, compiler, USB layer |
| 7 | **BSL** (SeaCAD or BslCAD stock, and rebrands: Gweike G2 and G3, Atomstack M4) | One young community library exists, but output is gated by an authentication chip, and Gweike's own logs show a licensing check at connect. Needs the owner's licensing decision first, then the machine | Command list and compiler. Windows would need a backend that talks through the vendor's Cypress driver |
| 8 | **Maker-proprietary galvo boards** (for example ComMarker Omni X) | No protocol evidence found | Unknown until identified |
| 9 | **Sealed consumer galvo machines** that only run their maker's app | Each is its own closed protocol. Not researched for this decision | The per-model adapter pattern of the existing xTool and LaserPecker adapters |

### No-go

| # | Family or line | Reason |
| --- | --- | --- |
| 10 | **JCZ LMC clones needing host-loaded firmware** | Would require shipping or loading a vendor firmware payload |
| 11 | **RKQ boards** (RK-CAD stock) | The only public knowledge found comes from decompiling the vendor program, which Beam Bench does not do or build on |
| 12 | **Industrial scan cards** driven through a vendor library | Proprietary libraries, and not the hobby and small-shop machines Beam Bench serves. Not researched in depth |

### Already available

LaserPecker LP4 and LP5 are compact dual-source machines (450 nm and
1064 nm) that take G-code.
They are already an Experimental row through the serial adapter and need no
galvo work. Owner reports for them would be useful now.

### Non-galvo controllers still listed as deferred

`controller-compatibility.md` lists Trocen and TopWisdom as not included.
Nothing found for this decision changes that.

| Controller | Verdict | Reason | Would reuse |
| --- | --- | --- | --- |
| Trocen (AWC708 family) | **Wait for a machine** | Vendor manuals describe the panel and wiring, not the wire protocol. No open reference or published protocol was found. Ethernet-capable, so a study would be network observation on an owner's machine | Ruida UDP runtime shape, staged upload, virtual controller, recovery rules |
| TopWisdom (TL-A1, TL-403 family) | **Wait for a machine** | Same position: a vendor manual only, no open reference found | Same as Trocen |

Neither is blocked by licensing as far as is known. They are blocked by the
absence of any reference and of a machine to observe.

## Before The Machine Arrives

Can be built now:

- Phase 0 identity capture and Phase 1 foundations;
- the Phase 2 JCZ LMC backend, its virtual board and golden vectors;
- the stop and laser-off tests for both;
- mm/s display and input ranges for galvo profiles (design and tests);
- the accepted first-use safeguards and the tester instructions for
  Phase 3;
- the Experimental JCZ choice itself, shipped in a normal release.

Needs owners of JCZ machines, not the project owner's machine:

- every hardware claim about the JCZ backend, and its move toward
  Supported.

Must wait for the owner's machine:

- whether the Ultra identifies like the rest of the G3 line;
- whether its board has the BSL authentication gate;
- any wire-level driver work for BSL, and only after the owner's decision;
- the source switching mechanism and the framing light;
- how the lens correction stored on the machine is applied;
- MOPA limits, timing delays and every default in a G3 Ultra preset;
- stop, cover and USB-loss behavior;
- every G3 Ultra validation step and any public support claim for it.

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
  manual asks for this backup too.
- The copy still matters, but for a different reason than first thought.
  Your machine keeps its own factory calibration inside it, so the stick is
  not the only copy. The stick is still the exact software and driver
  version your machine was tested with, and it may hold a factory backup of
  the calibration.
- Because the calibration is stored in the machine, do not run a firmware
  update, a factory reset or a recalibration until everything on this list
  is done.
- If the official software offers to save, export or back up parameters, do
  it once and keep the file next to the stick copy.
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
  open and connected. The expected Vendor ID is `04b4` and Product ID
  `1004`. Write down what you actually see, especially if it is `8613`. On a Mac: Apple menu, About This Mac, More Info, System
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

1. Does the Ultra show `04b4:1004` like the rest of the G3 line, before and
   after the official software connects? Does it ever show `04b4:8613`,
   which would mean the host loads firmware?
2. Which board type does it report, is there a second controller for Wi-Fi,
   autofocus or conveyor, and does the computer ever use the network path?
3. Does the command layout resemble the JCZ 12-byte list format?
4. What exactly switches between fiber and diode, and what prevents both
   from firing?
5. Which light does framing use (red indicator, blue light, or a laser
   source at low power), and which output controls it?
6. Lens correction is stored on the machine. Does the board apply it by
   itself, or must the host fetch it and send it back? What is the second,
   "red" set for?
7. Which MOPA source is fitted and which frequency and pulse width pairs does
   it allow?
8. What happens to a running job when USB is lost, the lid opens, or the app
   closes?
9. Can Beam Bench and the official software share the machine on Windows
   without swapping drivers each time?
10. Does the board refuse to emit until an authentication exchange
    succeeds, as the one publicly measured BSL board does? Gweike's logs
    show the licensing check. They do not show what happens without it.

## Decisions Needed From The Owner

1. **BSL authentication.** Whether Beam Bench may ever replay or perform the
   BSL board's authentication exchange. This decides whether G3 Ultra
   support is possible at all. It is now backed by first-party evidence:
   Gweike's own shipped logs show a licensing and crypto check on the board
   at every connect, and the software is the board vendor's product. Legal
   advice is reasonable here. Asking Gweike or the board vendor for
   permission or documentation is the cleanest route, and the vendor
   relationship is now clear enough to know whom to ask.
2. **Which first-use safeguards to keep.** Safeguards 5 to 7 (one-time
   acknowledgement, dry run before marking, first-marks power cap) are the
   ones to accept or trim. Safeguard 5 is an exception to the current
   no-extra-confirmation rule for Experimental choices.
3. **Which items from the ranked list to build** after item 1, and when to
   ask in the community group for EZCAD2 machine owners willing to report.
4. Resolved: the GLASER installer question. The owner approved the
   download and the packages were read on 2026-12-01.

## Sources

All accessed 2026-12-01.

- Gweike, [G3 product page](https://www.gweikecloud.com/products/g3)
  (variants including G3 Ultra, wavelengths, field, speed, software,
  connection).
- Gweike, [software and manuals page](https://www.gweikecloud.com/pages/gweikecloud-documentation)
  (GLASER downloads, G3 manuals, the G2 Cypress driver).
- Gweike, `CypressDriverInstaller.zip` (21,675,167 bytes, SHA-256
  `df94e05c372a674ead3b69af978c020a2237eab54684dc93d02028cb015ab3ec`) and
  `GLaser_v2.0.65_2026.04.24.zip` (412,619,794 bytes, SHA-256
  `334e2703adb1da93660393dbb729e16d2dc7e0a9ab4d95e7c23e3f4112af1f01`), both
  linked from the software and manuals page above and fetched 2026-12-01
  with the owner's approval. Only plain-text files were read (driver
  information file, runtime logs, change log). Nothing was run, no binary
  was inspected and no scrambled file was decoded. These were read in a
  separate project session and are recorded here from its notes.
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
- Community BSL library, [`gamerpaddy/CtrlBSL` at commit `2023b72`](https://github.com/gamerpaddy/CtrlBSL/tree/2023b7293758abc6116db198c5cadc94e24dd11d),
  2026-09-09 (USB identity, authentication gate, output latching, stop
  line, laser types, what is unverified). Evidence only, see Licensing
  Boundaries.
- MeerK40t, [issue 3161](https://github.com/meerk40t/meerk40t/issues/3161),
  opened 2026-01-12 (open request for BSL support, pointer to the community
  library on 2026-11-28).
- JCZ, [LMC and DLC board overview](https://www.ezcad.com/jcz-laser-control-board-solutions-lmc-dlc-series-for-industrial-laser-engraving/)
  (LMC is the EZCAD2 line, DLC is the EZCAD3 line, SDK for compatible
  projects).
- ComMarker, [B4 user manual](https://orders.commarker.com/wp-content/uploads/2024/05/B4-ComMarker-Users-Manual.pdf),
  file dated 2024-05-10 (driver names, stock software, correction file).
- ComMarker, [Omni 1 5W user manual](https://commarker.com/dist/js/uploads/Machines/OmniSeries/Omni1/Manual/Omni15WUserManual.pdf),
  file dated 2025-03-05 (driver names, stock software, correction file).
- Monport, [Fiber 50W user manual](https://cdn.shopify.com/s/files/1/0591/5128/6471/files/Monport_Fiber_50W_User_Manual_af59b7df-4eb0-46c3-ab15-35f5fd61f81f.pdf),
  file dated 2023-03-20 (stock software).
- OMTech, [FMM-J2MN, J3MN and J6MN manual](https://cdn.shopify.com/s/files/1/0280/0012/4993/files/FMM-J2MN-US_FMM-J3MN-US_FMM-J6MN-US.pdf),
  file dated 2024-03-19 (stock software).
- A hobbyist's [development log](https://forum.lightburnsoftware.com/t/personal-hackathon-devlog/185882),
  2025-12-13 to 2026-08-05 (RKQ boards, knowledge obtained by decompiling
  vendor software).
- Atomstack M4: a [reseller listing](https://4evatech.com/atomstack-m4-portable-fiber-laser/)
  and an [owner thread](https://forum.lightburnsoftware.com/t/struggling-to-get-lightburn-to-connect-atomstack-m4/154068)
  (stock software, suspected board family). Weak evidence.
- ComMarker Omni models: a [retailer comparison](https://www.laserbuying.com/blogs/articles/commarker-omni-1-vs-omni-x-vs-omni-xe-which-uv-laser-engraver-is-right-for-you)
  (proprietary board on later models). Weak evidence.
- Trocen, [AWC708C Lite manual](https://www.plexishop.it/pdf/Trocen%20AWC708C%20LITE%20user%20manual.pdf)
  and TopWisdom, [TL-A1 manual](https://www.manualslib.com/manual/3135251/Topwisdom-Tl-A1.html),
  as already cited in the controller detection matrix.
- [OPAL](https://github.com/opengalvo/OPAL), open firmware that turns G-code
  into XY2-100 scanner signals (experimental, per its authors).

Related decisions: [`ruida-feasibility.md`](ruida-feasibility.md),
[`lihuiyu-feasibility.md`](lihuiyu-feasibility.md),
[`controller-detection-matrix.md`](controller-detection-matrix.md).
