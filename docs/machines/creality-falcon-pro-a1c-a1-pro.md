# Creality Falcon Pro 10W, Falcon A1C and Falcon A1 Pro USB presets

- Presets, all version 1: `creality_falcon_pro_10w`, `creality_falcon_a1c_5w`,
  `creality_falcon_a1c_10w` and `creality_falcon_a1_pro_20w`.
- Scope: stock machines with their original blue diode module, through the
  USB serial connection and the existing GRBL adapter.
- Evidence level: Documentation-based. Physical Beam Bench testing is pending.
- Sources checked: 2026-12-01. Requested in the community group.
- Excluded: infrared modules, Wi-Fi connections, rotary accessories, autofocus
  and Z control, vendor camera features, offline card or USB-drive jobs, and
  replacement controllers or firmware.

## Shared defaults

All four presets start from the common GRBL USB defaults described in
[the common GRBL record](common-grbl-usb-presets.md): 115200 baud, S1000,
dynamic power (M4), front-left origin, buffered transfer, a 6000 mm/min
starting limit, no job header or footer, homing off and no automatic air
commands. The connected controller's valid `$30` takes precedence over S1000.
Applying a preset writes no controller settings and sends no homing command.

## Falcon Pro 10W

| Setting | Preset | Evidence |
| --- | --- | --- |
| Workspace | X 400 mm, Y 415 mm | The [manufacturer manual](https://wiki.creality.com/en/laser-engraver/falcon-pro-10W/user-manual) lists an engraving area of 400 mm x 415 mm. |
| Controller and transport | GRBL over USB serial | The manual states that a PC controls the machine over the USB-C cable with GRBL sender software. An [owner's startup log](https://forum.lightburnsoftware.com/t/need-help-with-firmware-update-steps-and-getting-homing-to-work-on-creality-falcon-pro-10-w/185214) shows `Grbl 1.1f`, `[VER:1.1f.20220810:]` and the CV30-Pro firmware. |
| Baud and power scale | 115200, S1000 initially | Not published for this model. These are the GRBL starting values, matching the related [CR-Laser Falcon record](creality-cr-laser-falcon.md), where an owner readout reports `$30=1000`. Confirm on the connected controller. |
| Homing | Off | The same owner log shows limit switches with `$22=1` and a homing fault on that unit. The preset leaves homing off. Verify the switches before enabling it. |
| Air assist | No automatic commands | The manual describes a separately connected air pump and no host command for it. |

## Falcon A1C 5W and 10W

Creality's [connection guide](https://wiki.creality.com/en/laser-engraver/falcon-a1c/lightburn-guide)
links one [device profile](https://wiki.creality.com/creality_falcon_a1c.lbdev)
for the A1C. Its SHA-256 is
`ee5c59a7cdaec61c32a9b2344e0a93ae8d6f37a358dcfda8ed3af45c6926e336`.
Only factual settings are used. The vendor file is not redistributed.

| Setting | Preset | Evidence |
| --- | --- | --- |
| Workspace | X 150 mm, Y 150 mm | The device profile gives `Width=155`, `Height=155`. The [manufacturer FAQ](https://wiki.creality.com/en/laser-engraver/falcon-a1c/a1c-faq) gives a maximum working area of 150 x 150 mm. The preset uses the smaller published area. |
| Controller and transport | GRBL, USB serial, 115200 baud | Device profile `Name=GRBL`, `Type=Serial`, `BaudRate=115200`. The FAQ describes the Type-C port as the computer data connection. |
| Origin | Front left | No X or Y mirror and no axis swap in the profile. Physical axis directions need confirmation. |
| Power | S1000 initially, dynamic M4 | Profile `S_Scale=1000` with the standard GRBL driver. |
| Homing and air assist | Off, no automatic commands | Profile `HomeOnStartup=false`, `AirAssistM7=false`. No host air command is established. |
| Transfer and output | Buffered, no header or footer, feed moves for overscan | Profile `TransferMode=0`, empty start and end G-code, `UseG0ForOverscan=false`, `ForceSValueOutput=false`. |

The 5W and 10W modules share the frame and the single published profile, so
the two presets differ only by name. Module wattage does not change the S scale.

## Falcon A1 Pro 20W

Creality's [connection guide](https://wiki.creality.com/en/laser-engraver/falcon-a1-pro/lightburn-guide)
links a [device profile](https://wiki.creality.com/falcon_a1_pro.lbdev).
Its SHA-256 is
`c90c28bade39114c082cf18abd2e50783f55ff2e467becbd1b3da47578f929dc`.
Only factual settings are used. The vendor file is not redistributed.

| Setting | Preset | Evidence |
| --- | --- | --- |
| Workspace | X 358 mm, Y 268 mm | Device profile `Width=358`, `Height=268`. The [manufacturer FAQ](https://wiki.creality.com/en/laser-engraver/falcon-a1-pro/faq) gives the same 358 x 268 mm maximum working area. |
| Controller and transport | GRBL family, USB serial, 115200 baud | Device profile `Type=Serial`, `BaudRate=115200`. The FAQ states that GRBL sender software controls the machine in real time over the data cable. |
| Origin | Front left | No X or Y mirror and no axis swap in the profile. Physical axis directions need confirmation. |
| Power | S1000 initially, dynamic M4 | Profile `S_Scale=1000`. Confirm `$30` and `$32` on the connected controller. |
| Homing | Off | Profile `HomeOnStartup=false`. The profile's optional macros use per-axis homing commands that are specific to this firmware. They are not copied. |
| Air assist | No automatic commands | The FAQ states that the machine starts and stops its own air pump during processing. Profile `AirAssistM7=false`. |
| Transfer and output | Buffered, no header or footer, feed moves for overscan | Profile `TransferMode=0`, empty start and end G-code, `UseG0ForOverscan=false`, `ForceSValueOutput=false`. |

Open points specific to the A1 Pro:

- The manufacturer profile selects the LPC variant of the GRBL driver, and the
  [published setting list](https://wiki.creality.com/en/laser-engraver/falcon-a1-pro/grbl)
  includes PWM settings `$33` to `$36` and a fourth axis. The startup banner
  that the controller reports to Beam Bench is unverified. If the controller
  is not identified as GRBL, the owner must choose the controller explicitly.
- Whether the machine must be homed from its own controls before a USB job is
  unverified.
- Autofocus, Z homing and the 2W infrared module are outside this preset.

This preset replaces the earlier "verify before adding" note in the Creality
catalog audit for the stock 20W configuration only. Owner validation is the
next step for the points above.

## Validation

Shared software regressions apply each preset to a saved profile and a bound
project, then run the real planner and GRBL emitter. They check the exact
workspace, front-left placement, 25% power mapping to S250, M4/M5, and the
absence of homing and air commands. A connected mock controller reporting
`$30=255` keeps that value when each preset is previewed or applied. The
profile dialog tests cover preview, explicit application and resulting size.
The description and advisory reuse existing translated wording in all 23
languages.

No physical machine was connected. Connection and reconnection, laser-off
jogging and framing, vector and raster output, pause, resume and cancel remain
Not run for all four models.
