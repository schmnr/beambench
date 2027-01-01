# Expanding the machine preset catalog

Beam Bench can add presets without the maintainer owning every laser. Validate
controller behavior through shared protocol tests, check model defaults against
published specifications, and use owner reports to establish physical-machine
coverage. A preset supplies settings; it does not establish that every feature
or hardware revision has been tested.

Laser manufacturers and hardware partners can also submit declarative JSON
profiles that ship through Beam Bench's signed laser catalog without Rust code
changes — see [Machine Profiles for Laser Manufacturers](for-laser-manufacturers.md).

## Evidence levels

| Level | Evidence needed | Can ship? |
| --- | --- | --- |
| Documentation-based | Exact model and scope, sources for control settings, explicit choices for missing or conflicting specifications, and passing relevant software tests | Yes, using an existing controller adapter and stating that physical testing is pending |
| Community-tested | The above plus a reviewed owner report with Beam Bench version, preset version, firmware, modifications, and results for the checks below | Yes, with coverage limited to the reported configuration and operations |
| Needs review | Important control settings remain unexplained, or a reproducible failure invalidates the current defaults | Keep new entries out of the catalog; investigate, correct, or withdraw affected existing entries |

Maintainer ownership is not an admission requirement. A reviewed community
report counts as physical-device evidence. Do not use an unqualified
"certified", "fully compatible", or "all features tested" claim. Multiple
independent reports increase confidence without changing the tested scope.

The controller adapter's status in [controller compatibility](controller-compatibility.md)
is separate. A community-tested preset does not automatically remove an
adapter's Experimental status. A new protocol still needs adapter development
and protocol tests before a preset can make it usable.

## Adding a preset

1. In **Machine Profiles** or **Device Settings**, use **My laser is not listed**
   to fingerprint a plugged-in laser and send its controller details, or use
   **Request a machine preset** beside the preset picker. No account is required. Requests can
   start with a model name and manual link; owning the machine is optional.
   [Beam Bench Support](https://beambench.com/support) also offers email links.
   Contributors who already use GitHub can use the **Machine preset request
   or test report** issue form.
   Prioritize requested machines with an existing controller adapter and clear
   specifications. Group work by controller family to reuse test coverage.
2. Create a short evidence record in `docs/machines/`. Record exact model,
   firmware scope, source URLs and access date, setting rationale, unknowns,
   and test status. The [S9 record](machines/sculpfun-s9.md) is an example.
   Separate stock hardware from extension kits, changed boards, added limit
   switches, automatic air pumps, and rotary attachments.
3. Verify transport, baud, workspace, origin, power scale, power mode, homing,
   air commands, and job headers/footers. Manufacturer manuals, firmware source,
   and manufacturer-published profiles are useful evidence. Extract factual
   settings and cite them; check licensing before copying files or code.
   Marketing wattage and material cutting speeds do not establish the
   controller's power scale or motion limits.
4. Add the entry to `profile_presets()` in
   `crates/beambench-service/src/ops/profiles.rs`, with a stable ID, version,
   and a comment linking its evidence record. The app, CLI, and API already
   read this list. Use the description for the evidence level and the existing
   advisory for setup decisions a user needs to make. Localize new copy in all
   supported locales. Do not infer an exact model from a generic GRBL banner
   or a USB chip shared by many machines.
5. Add tests for the settings that affect output. Exercise profile application,
   workspace placement, power mapping, and optional commands through the real
   planner/emitter. Reuse existing controller and streaming tests. Add virtual
   controller fixtures when a model introduces protocol behavior. Run the
   catalog checks, relevant backend/frontend tests, formatting, and lint checks.
6. Ship a documentation-based preset once that review passes. Invite owner
   validation through **Share machine test results** in the app. Update its evidence record and
   description after reviewing a completed report. A connection-only report
   remains partial evidence, not proof that jobs complete correctly.

Unknown optional features stay disabled. Never guess air-assist commands from
a related model or enable homing because a controller supports the command.
When published travel dimensions conflict, document the conflict and choose a
defensible smaller starting workspace if the axes are known. Uncertainty about
power mapping or required control commands needs resolution before inclusion.

Presets ship with the app through normal reviewed releases. Existing profiles
are not silently rewritten. Increment the preset version when defaults change;
users can preview the diff and explicitly reapply it. Evidence-only updates can
keep the settings version. Explain urgent corrections in release notes.

## Owner validation

Save and activate the profile used for testing, then choose **Share machine
test results** beside the preset picker in **Machine Profiles** or **Device
Settings**. Confirm the exact model and describe the results below. No GitHub
or Beam Bench account is needed. A reply email is optional. Users can inspect
**What gets sent**, submit for a report ID, or save a report file if sending
fails. [Beam Bench Support](https://beambench.com/support) offers email links
for users who cannot open the app or have an older version without these buttons.

Test reports include app/system details, saved active-profile settings and
available firmware details. They exclude project data, device identifiers,
logs and the previous job. Preset requests include app/system details and the
user's text, without unrelated active-machine diagnostics. Reports remain in
the existing private feedback intake. A report requires review before it can
change a preset's evidence level.

If more settings are needed, owners can export a `.bbprofile` file separately.
Export omits local connection and camera details, but names, notes and custom
G-code remain; review those before sharing it by email or in an optional GitHub
issue. The in-app catalog form does not attach projects or profile files.

Record Pass, Fail, Not run, or Not applicable for each check. Follow normal
machine precautions and do not enable accessories or capabilities just to
complete this list.

| Check | Useful evidence |
| --- | --- |
| Connect and reconnect | OS, connection type, firmware banner, and stable status replies |
| Jog with laser off | X/Y directions and measured distance; use short moves within known travel |
| Frame with laser off | Position and dimensions agree with preview in the tested Start From mode |
| Small vector job | Correct size, position, power behavior, and reported completion |
| Small raster job | Correct orientation, spacing, power behavior, and reported completion |
| Pause and resume | Motion/output stop as expected, then the job continues correctly |
| Cancel | Job stops, output turns off, and subsequent recovery works |
| Homing or air assist | Only if fitted and configured; record which commands and hardware were tested |

A complete base-machine report covers the first seven rows. Unsupported
operations on other controller families can be Not applicable with a reason.
Failures stay visible in the evidence record until resolved. Recheck the
affected operation after changing defaults or controller behavior; routine
unrelated releases do not require every owner to repeat every test.

## Keeping the workload manageable

- Start with requested models that use GRBL and other existing adapters.
  Review small batches within one family, with separate defaults where hardware
  differs. Brand-wide compatibility claims are too broad.
- Let owners contribute profiles and test reports without writing Rust. A
  maintainer or coding assistant can turn reviewed settings into an entry.
- Ask manufacturers for their public setup profiles and firmware references.
  Those help establish defaults even before a community tester is available.
- Preserve regression cases from reports in shared automated suites so one
  controller fix benefits every preset using that adapter.
- Keep existing presets in service while their evidence records are backfilled.
  Their presence alone does not grant a new Community-tested label. Prioritize
  records for entries involved in support requests or settings changes.

The initial expansion candidate is the S9. Next candidates should come from
requests and usable source material, including related SculpFun models if their
own specifications support an entry. Do not copy the S9 defaults across a brand.

## Evidence records

- [Laser Tree K1 USB presets](machines/laser-tree-k1.md) cover the Mini 10 W,
  Mini Plus 20 W and Pro 30 W and 40 W.
- [Snapmaker 2.0 USB presets](machines/snapmaker-2.md) cover the 250 and 350
  series with 20 W and 40 W heads. Both groups await physical testing.

- **Wainlux X2 (12W module)** is a USB GRBL starting point based on an
  owner's report with a replacement module. It uses 200 × 150 mm travel,
  front-left origin, 115200 baud, 6000 mm/min maximum, synchronous transfer
  and an S maximum of 1000. Verify travel, the controller's `$30` scale and
  orientation with the beam off. Homing and automatic air assist start off.
  Physical testing in Beam Bench is pending.
- [11 Carverall presets](machines/carverall-usb-presets.md) cover the
  K15 Pro, A1 Pro and X1 Pro (JL9).
- [Five LaserPecker slide presets](machines/laserpecker-slide.md) cover
  the LP2 Plus, LP4 and LP5 on the Beta LaserPecker adapter.
- [Four K40 Smoothieware upgrades](machines/k40-controller-presets.md#smoothieware-upgrades)
  cover the OMTech K40+ Control Card, Cohesion3D LaserBoard and Mini,
  and Smoothieboard 4XC.

- [10 BlazeX USB presets](machines/blazex-usb-presets.md) cover additional
  M3 heads, M3 Pro and M2 Pro.
- [Six K40 GRBL and Nano presets](machines/k40-controller-presets.md) cover the VMS
  Tech LX2b and LX4s, Mini Gerbil 2 and 3, and Beta Lihuiyu M2
  and M3 Nano Direct USB.
- [21 Genmitsu module presets](machines/genmitsu-laser-modules.md) cover
  Kiosk and Kortek IR, LC-60A 10W and laser-equipped CNC frames including Cubiko.

These three groups are documentation-based and await physical testing.

- [18 more ACMER presets](machines/acmer-usb-expansion.md) cover S1, K1,
  P1 with and without L60, P1 S Pro 20W, single-source P3 and X1.
- [16 Genmitsu presets](machines/genmitsu-usb-presets.md) cover Kiosk,
  Kortek, Kintix, L8, LE5040, Jinsoku LE-1620 and Jinsoku LC models.
- [Two ELIDOR Z6 presets](machines/elidor-usb-presets.md) cover 6W and 12W.
- [16 NEJE frame presets](machines/neje-usb-presets.md) cover Master 2,
  Master 2S, 3, Max 4 and 5.

These four groups are documentation-based and await physical testing.

- [AlgoLaser Alpha MK2 20W](machines/algolaser-alpha-mk2-20w.md) with stock frame and USB controller.
- [31 additional AlgoLaser USB presets](machines/algolaser-usb-presets.md)
  cover DIY KIT including MK3 15W, Alpha, Delta, Pixi, T150 Pro and selected
  extended frames. Physical testing pending.
- [15 Mecpow USB presets](machines/mecpow-usb-presets.md) cover M1, X3,
  X3S, X4 and X5 variants, including EX3 and X3S extensions. Physical testing pending.
- [CNC 3018 Pro laser conversion](machines/cnc-3018-pro.md) with the Awoopecker V3.1
  board and limit switches. Owner-documented settings, physical preset testing pending.
- [Ortur and Aufero USB serial presets](machines/ortur-usb-presets.md):
  Laser Master 1/2, module-specific 2 S2, Pro and 3/LE frames, H10, H20,
  R1/R2, F20/F20 Pro, Aufero models and factory extensions. Documentation-based, physical testing pending.
- [Artilume USB catalog, 18 presets at version 1](machines/artilume-usb-presets.md):
  T1, T1-P, U1 and A4 with documented diode and IR modules. T1 and U1 retain
  their different X/Y travel. Documentation-based, physical testing pending.
- [Monport GRBL K40 presets, version 1](machines/monport-usb-presets.md):
  K40 GRBL 2.0 and K40 Pro 40W, 300 x 200 mm with rear-left coordinates.
  Includes an audit of other Monport families. Physical testing is pending.
- [Creality CR-Laser Falcon USB presets, version 2](machines/creality-cr-laser-falcon.md)
  cover the original 5W, 7.5W and 10W models. Beta applies to stock CV-30 USB machines only.
- [Creality Falcon Pro 10W, Falcon A1C 5W/10W and Falcon A1 Pro 20W, preset version 1](machines/creality-falcon-pro-a1c-a1-pro.md):
  documentation-based USB presets with model-specific workspaces, physical testing pending.
- [Creality Falcon A1 10W, preset version 2](machines/creality-falcon-a1-10w.md):
  Beta for stock USB, X 381 x Y 305 mm. Physical testing pending.
- [ACMER USB presets, version 1](machines/acmer-usb-presets.md):
  P1 S Pro 6W/10W, P2 10W/20W/33W, S2 Pro 36W/48W and the P3 IR & Diode,
  whose laser is chosen with the switch on its head.
  Documentation-based, physical testing pending.
- [Sculpfun S9, preset version 1](machines/sculpfun-s9.md): documentation-based,
  physical testing pending.
- [Sculpfun S30 Pro 10W, preset version 1](machines/sculpfun-s30-pro-10w.md):
  documentation-based, physical testing pending.
- [Creality Falcon2 Pro 22W, preset version 1](machines/creality-falcon2-pro-22w.md):
  documentation-based USB preset, 400 x 415 mm, physical testing pending.
- [Creality Falcon2 Pro 40W, preset version 1](machines/creality-falcon2-pro-40w.md):
  documentation-based USB preset, physical testing pending.
- [Creality Falcon2 Pro 60W, preset version 1](machines/creality-falcon2-pro-60w.md):
  documentation-based USB preset, 400 x 400 mm, physical testing pending.
- [Two Trees TT-5.5S, preset version 1](machines/twotrees-tt-5-5s.md):
  documentation-based USB preset with M3, physical testing pending.
- [Longer RAY5 10W, preset version 1](machines/longer-ray5-10w.md):
  documentation-based GRBL 1.1 USB preset, physical testing pending.
- [Longer RAY5 5W/20W/40W and Laser B1 20W/30W/40W, preset version 1](machines/longer-usb-presets.md):
  documentation-based USB presets with model-specific workspaces and controls,
  physical testing pending. Includes the remaining LONGER candidates and blockers.
- [Longer Nano 6W, Nano Pro 12W and Nano Duo](machines/longer-nano.md)
  use USB at 921600 baud. Nano 6W and Nano Pro 12W (100 × 100 mm, preset
  version 1) are Beta. Nano Duo (160 × 140 mm, preset version 2) uses
  separate blue and infrared presets. Both remain Experimental pending
  hardware confirmation of source selection.
- [Creality Falcon T1C, preset version 1](machines/creality-falcon-t1c.md):
  Documentation-based USB presets (Beta), 120 x 120 mm, with per-layer
  selection of 450 nm blue or 1030 nm infrared and legacy single-source
  presets. Physical testing pending.
- [WeCreat Lumos, Lumos Flex and Lumos Fiber 50W, preset version 1](machines/wecreat-lumos.md):
  Experimental documentation-based USB presets at 1000000 baud, 116 x 116 mm. The
  Lumos and the Flex select 455 nm blue or 1064 nm infrared per layer, and the
  Lumos also has legacy single-source presets. Jobs are sent one line at a time.
  Records the known departures from standard GRBL. Physical testing pending.
- [WeCreat Vision, Vision Pro and Vista](machines/wecreat-vision-vista.md)
  use USB at 500000 baud. The Vision and Vista presets are version 1.
  Vision Pro 45W is Experimental at version 2. Read the lid and fan warnings
  before use. Physical testing pending.
- [FLUX USB presets](controller-compatibility.md#current-compatibility)
  cover beamo, HEXA, Beambox and Beambox Pro with the bridge cable.
  Beambox II uses USB-B and its own job commands. All five are Experimental.
- [Makerbase MKS LS ESP32 PRO V2.2](controller-compatibility.md#current-compatibility)
  is an Experimental GRBL template for custom machines. Replace the example
  travel limits with the measured travel before moving.
- [xTool F1 and F1 Ultra](machines/xtool-f1.md) use the Beta V2 presets
  on port 28900 for current firmware over USB networking or Wi-Fi.
  The four source-specific G-code presets for older firmware on port 8780
  remain Experimental. Physical testing is pending.
- [Common GRBL USB expansion, 34 presets at version 1](machines/common-grbl-usb-presets.md):
  Ortur/Aufero, AtomStack Pro V2, standard Falcon2, Sculpfun S10/S30/Ultra and
  Two Trees TT, TTS, TS1 Mini, TS2/Max and TS3 flatbed. Includes manual positioning
  for the TTS-55 Pro. Documentation-based, physical testing pending.
- [AtomStack USB catalog, 37 presets at version 1](machines/atomstack-usb-presets.md):
  Swift, original A5/M-series, Pro/V2/Max revisions, P1 blue diode, Kraft Lite,
  Kraft Dual Laser (laser chosen with the button on the machine), Hurricane
  and Glacier. Includes exact baud, travel and air-command differences.
  Documentation-based, physical testing pending.
- [xTool D1/D1 Pro](machines/xtool-d1.md): ten Beta stock-module
  presets, five USB and five Wi-Fi, including the D1 Pro 1064 nm IR module. Physical testing pending.
  USB uses 230400 baud and physical-button start/resume.
- [xTool S1](machines/xtool-s1.md): four USB presets (10W, 20W and 40W blue at 498 × 319 mm, Beta; 2W IR at 470 × 305 mm, Experimental), synchronous one-line-at-a-time streaming. Documentation-based, physical testing pending.

Existing S30 Pro Max, ACMER S2, xTool M1, and LaserPecker entries predate this
record format. Their current scope remains in the controller compatibility
document and existing tests; backfill records without inventing test history.
Generic GRBL is a configurable fallback and does not represent a specific model.
