# WeCreat Vision, Vision Pro and Vista presets

- Evidence level: Documentation-based. The project has never run these presets
  on a physical machine.
- Sources checked: December 25, 2026.
- Scope: the enclosed diode lasers over USB serial. Wi-Fi, the camera,
  autofocus, the rotary, the conveyor and the 2 W infrared module are not
  covered.

## Models and defaults

| Model | Preset ID and version | Workspace X × Y | Baud | Power |
| --- | --- | --- | --- | --- |
| Vision (20 W / 40 W) | `wecreat_vision`, v1 | 420 × 290 mm | 500000 | S1000 |
| Vision Pro (45 W) | `wecreat_vision_pro`, v2 | 500 × 320 mm | 500000 | S1000 |
| Vista (10 W / 20 W) | `wecreat_vista`, v1 | 415 × 295 mm | 500000 | S1000 |

The Vision Pro 45W preset is Experimental. Job setup, pause and stop
are unconfirmed. Keep the lid closed and stay at the physical controls.

All three use the existing GRBL adapter and a rear-left/top-left origin.
Homing on connect is off. Jobs are sent one line at a time. The profile speed
is 36000 mm/min, the manufacturer's 600 mm/s maximum for the Vision. It is also
used for the other two, whose maximum was not found. It is an upper limit, not
a material recommendation.

Every job starts with `M14S1`, `M15S1` and `M16`, and ends with `M6`.

## Evidence

- The [Vision](https://wecreat.com/products/wecreat-vision) and
  [Vision Pro](https://wecreat.com/products/wecreat-vision-pro) product pages
  give their work areas. The
  [Vista](https://wecreat.com/products/wecreat-vista-the-better-crafter-laser)
  page gives its 415 mm width. Its 295 mm depth, the USB speed and the origin
  come from the manufacturer's device settings.
- Owners of the Vision and the Vista posted the start and end commands from the
  manufacturer's device settings. One of them says that `M14` and `M15` start the
  head and exhaust fans. What `M16` does is not published.
- The Vision Pro's start and end commands were not posted. It gets the same
  ones because its newer settings also use `M14`, `M15`, `M16` and `M6`.

## Known limits

- **Lid switch.** Owners of a Vista and a Vision Pro report that opening the
  lid did not stop a job sent by other software. Treat the lid as if it had no
  switch: keep it closed, and use Stop in Beam Bench or the power switch. The
  presets show this warning when you choose one.
- **Fans.** A Vista owner reports that the exhaust and head fans stopped partway
  through a job sent by other software while the laser kept going. The cause is
  not known. Stay with the machine, and stop the job if the fans stop.
- Newer manufacturer settings also shift the origin for the camera, adjust the
  head's height and send `M16` after every fast move. These presets do none of
  that. Artwork can land about 1 to 2 cm away from where the manufacturer's
  software puts it. Frame first.
- `$$` may return no values. Beam Bench then uses the preset's S1000 scale.
- Focus with the machine's own controls or software before a job.

## Reporting

If a job stops early or lands in the wrong place, use **Help > Report a
Bug...** and name the machine.
