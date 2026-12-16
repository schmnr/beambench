# LaserPecker Slide Extension presets

Version 1, documentation-based. Sources checked December 16, 2026.
The LaserPecker adapter is experimental. Physical testing is pending.
Use the matching slide accessory and confirm the selected source before
starting a job. Return to the regular preset after removing the accessory.

| Machine | Source | Job start, in order |
| --- | --- | --- |
| LP2 Plus | Built-in diode | `M3031` |
| LP4 | 450 nm | `M3031`, `M3010` |
| LP4 | 1064 nm | `M3031`, `M3011` |
| LP5 | 450 nm | `M3031`, `M3010` |
| LP5 | 1064 nm | `M3031`, `M3011` |

The [LP2 Plus operating guide](https://support.laserpecker.net/hc/en-us/articles/14066572295695),
[LP4 slide setup](https://support.laserpecker.net/hc/en-us/articles/9518023273103),
[LP5 guide](https://support.laserpecker.net/hc/en-us/articles/10178115995407)
and [LP5 commands](https://support.laserpecker.net/hc/en-us/articles/10710301115535)
give the slide dimensions and mode commands. Use X 160 × Y 300 mm.
The LP2 Plus guide gives both 70 mm/s and 4500 mm/min. The preset uses
the lower limit, 4200 mm/min. The LP4 and LP5 also start at this conservative
speed for slide motion.

Use the [LaserPecker serial adapter and compatible firmware](../controller-compatibility.md#laserpecker-notes).
The presets retain the regular profiles' 460800 baud, rear-left origin,
S255, dynamic power and buffered transfer. Homing, air commands, G0 overscan
and repeated S words start off. There is no footer. Regular mode sends
`M3030` at the start of a job. Rotary dimensions depend on the object
and are outside the slide presets.

The [original LP2](https://support.laserpecker.net/hc/en-us/articles/7322687094543)
and [LP3](https://support.laserpecker.net/hc/en-us/articles/7517630397711)
lack a documented compatible desktop G-code path. Do not select LP2 Plus
for those machines.

Software tests cover profile preview and persistence, workspace placement,
mode and source order before vector and raster output, S64 at 25%, M5 and
selection of the serial adapter. See [physical checks](../machine-presets.md).
