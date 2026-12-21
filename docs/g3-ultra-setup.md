# Using a G3 Ultra with Beam Bench on Windows

## Setup and backups

1. Close the other controller app before using Beam Bench over USB. Retain the working Windows USB driver. Open **Set up galvo laser** for the intended device.
2. Use **Read from the laser** to get a fresh draft even if a local settings folder was detected. Check the lens field, corrections, camera, height table, lift and input/output assignments. The draft is separate from your saved profile.
3. Expand **Advanced laser parameters**. Check each source separately. Lens offsets use X then Y in millimetres. The two MO times are opening and closing in microseconds. The curve is a series of stored percentage values. A blank field or an unresolved item does not establish a hardware limit.
4. **Back up settings from the laser to this computer** starts a fresh read after you choose a destination. It writes the files the board returns into a new Beam-Bench-galvo folder and verifies each copy. Keep the folder private. The number of files varies by board. This backup excludes jobs, presets on your PC and firmware.
5. To reopen a backup, use **Choose folder** and select the folder containing config, not the config subfolder. Review the draft before adding the machine. This does not restore the controller or replace your previous profile.

## Local alignment and timing

With the laser disconnected, choose the folder of a verified backup in galvo setup. Under **Advanced laser parameters**, expand **Local alignment** for the intended source. X and Y are absolute offsets in mm. Rotation is in degrees. Use measured values only. The local editor limits the change from the imported values to 2 mm total translation and 2 degrees. Cancel inside a source discards its pending change. Saving regenerates the selected map from the verified correction table and activates a separate profile. Keep the original profile for comparison. A missing or unverifiable map cannot be adjusted.

**Nine-point alignment** accepts measurements taken with the original imported settings for that source. Use the same field-centred scanner coordinates for both sets, in millimetres. Do not paste camera pixels, top-left workspace coordinates or measurements from a previously adjusted profile. Enter one row per point, for example `-30 30 -29.95 30.04` means target X and Y followed by observed X and Y. Use spaces or tabs between numbers. Include each intersection of three distinct X positions and three distinct Y positions once.

The fit corrects a uniform shift and rotation. RMS and Max show the remaining distances after the fit. Apply only copies the suggested values into the draft. The tool disables Apply above 0.1 mm maximum residual or the editor limits. These are software checks, not a machine accuracy rating. The fit does not correct scale, skew or lens distortion. Repeat measurements independently before relying on an adjustment.

**Use timing shared by all saved pens** appears only when every pen in every imported source agrees on all seven supported fields. It starts off. Select it to inspect the proposed timing before saving a new profile. It copies jump speed, two jump delays, the long-jump threshold, on and off delays and corner delay. Beam Bench uses a distance threshold to choose one of two jump delays. Equivalent physical behavior has not been established. Source power and pulse settings are independent.

For an imported profile, open **Advanced laser parameters** in connection settings, then **Machine profile timing** and **Timing**. Disconnect first. Save to change the default for layers without their own timing override. Retain a record of the previous values. This does not change the backup or write to the controller.

## Pointer and height

In the saved profile, expand **Advanced laser parameters**. **Pointer offset** stores the measured difference between the pointer and a corresponding mark in drawing axes. Use the original uncorrected measurement. Enter pointer minus mark, in mm. The total offset is limited to 5 mm by this editor. Disconnect to edit. Framing subtracts this offset and checks field bounds. Marking geometry and the correction tables are unchanged. Enter zero on both axes to remove compensation.

Open **Autofocus height table** to inspect the imported camera calibration. The graph shows camera row against table height. Enter a Y pixel row for its interpolated X and table height. This does not move the lift. Table height is a calibration value, not a movement command or a measurement of available travel. The graph always shows the factory table.

## Measure and calibrate height on macOS and Windows

Use the ruler icon **Measure height** beside **Autofocus** to take a stationary camera reading. It uses the active height curve. The value is in camera calibration coordinates, which differ from the relative Z counter and the physical gap you measure with a ruler.

For a G3 with an imported camera table and focus distance, open **Device Settings → Calibrate height**. The original camera must be selected. If the controller files no longer match, import the current machine settings first.

1. Clear the bed, lay a flat matte sheet under both dots and start within the calibrated range. Leave the lift path clear. Stay at the machine throughout the scan. Use **Stop** to interrupt it.
2. Choose **Start scan**. The camera locates the low end of its calibrated track without seeking a limit switch. The lift then rises in 2 mm intervals. The camera checks each position against the controller counters. Allow several minutes.
3. When the scan ends, use the arrows and a ruler to set the physical focus distance specified for your lens. Remove the ruler and choose **Save focus position**. Beam Bench checks fresh images before replacing the local curve. Canceling leaves the previous calibration in place and the lift at its current position.
4. To remove the local curve, choose **Restore factory calibration** and confirm. The controller files and camera overlay alignment remain unchanged.

A new scan needs a readable, matching factory table. It cannot initialize a blank controller. The wizard rejects a ruler reference more than 5% of the factory height span away from the original focus region. If a dot is outside the track, move closer to the normal working height before retrying.

## Test optical focus

Choose **Laser Tools → Focus Test** on a G3 with a calibrated lift and rotary mode off. The test uses the middle of the field. Place a flat sample with a fresh area there, check clearance above and below, and use **Frame** to verify placement. The pattern occupies 19.2 × 25 mm. Check the source, speed, power, frequency and pulse width before starting. Use the enclosure and keep the cover closed during marking.

**Start** marks seven rows. Count from the isolated row at the high end. Row 1 is three steps above the starting height, row 4 is the starting height and row 7 is three steps below it. The lift normally returns to the start. After a stop or fault, check the lift before moving or retrying.

Each row has two focus cues. Compare the same columns across rows in consistent light.

- **Stripes** get closer together across five patches, with center spacings of 0.20, 0.15, 0.10, 0.05 and 0.03 mm. Look for the row where the finest visible stripes stay distinct and continuous. You can ignore columns that look solid in every row.
- **Squares** sit across a wider gap beside the finest stripes. Each uses 0.05 mm spacing at half the selected power, rounded to whole percentages for fiber. Look for strong, even contrast against the card. The coating and settings affect contrast, so a brighter square alone does not prove best focus.

After the lift returns, leave the sample flat under both dots. Select the sharpest row and choose **Use as autofocus target**. Confirm the source and signed lift change. For example, row 2 at a 0.2 mm step raises the lift 0.4 mm. Beam Bench checks the starting position, moves once if needed, compares the camera readings with the travel, and saves the measured height for that source. Future autofocus runs use that height with the same setup. If all rows look alike, keep your current reference and repeat on a fresh area at a smaller step.

The row selection belongs to the completed test and connection. If you have already moved the lift to the winning height, use **Save focus position** with the same sample in place. This saves the current height without moving the lift. **Reset focus** removes that source’s adjustment for this setup. Use **Measure height** for a fresh camera reading. The G3’s physical Up and Down buttons can change its counter in the same direction. The diagnostic axis counter cannot establish the head height. Recheck focus if you change lenses.

## Working with two sources

When a project has enabled entries for both sources, the Laser panel offers one button per source. Selecting one disables other outputs, including sub-layers, in the current project. It does not start a job. Keep a copy of the mixed project and check the enabled entries, source, focus, placement and preview for each separate job. Undo the selection to restore the original entries before selecting the second source. If you have made other edits since selection, reopen the original mixed copy instead. Do not overwrite the original with the filtered version.

An interrupted run is not a completed run. A ready reply with activity 3 can occur between lists. Beam Bench waits for a separate idle state after the final Stop. Treat a missing confirmation as unresolved. Stop and a new start were tested on a simulated controller only. There is no automatic restart, no promise of resuming at the stopped position, and no verified rapid restart interval.

## Where the controls are

| Task | Beam Bench | Difference to check |
|---|---|---|
| Area and correction | Galvo setup shows each imported field, X/Y offsets, rotation, mirror settings and correction fingerprint. | Inspect the source-specific values in the draft. No new nine-point calibration writer. |
| Laser | Source limits in device settings. Power, frequency and pulse width in layer settings. | The inspector shows the imported source data. It does not rewrite the board's power curves or verify permitted frequency and pulse combinations. |
| Ports | Setup shows the door input and source output. The Laser panel has board checks. | No reassignment of external start, autofocus, auxiliary or safety signals. |
| Indicator | Framing has rectangle, hull and contour options. Camera work light has separate brightness presets and Apply on G3 profiles with a selector. | The camera lamp is separate from the positioning pointer. On uses 23. Off and thirteen measured nonzero levels are available. Pointer offset is separate from source alignment. No pointer scale or speed editor. |
| Height | Lift and autofocus on the Laser panel use the imported calibration. | Local recalibration needs an existing factory table. No limit-switch homing or controller calibration writes. |
| Timing | Machine and sub-layer timing controls include jump speed and settling, laser on/off and corner delay. | The direct BSL encoder does not apply the separate scanner mark-end field. Timing options from another controller may have a different meaning. |
| Materials | Use Beam Bench's material library and material tests. | Attaching a factory project for analysis does not import its artwork or convert its presets. |
| Parameter | Read from USB, inspect, back up, reopen a folder, save a local machine profile. | No board writes or factory reset. |
| Other equipment | Existing camera, positioning and rotary features have their own controls. | Fan, purifier, slide, embossing, automatic MOPA/diode switching within one job and rapid restart remain unverified. Keep the vendor software available for remaining tasks. |

## Private evidence for other machines

On the wizard review screen expand **Private USB archive on this computer**. Select existing single-device classic USB PCAP files from USBPcap or usbmon. Use the separate pickers for test projects and supported board files. You can make multiple selections from different subfolders. Select one machine per archive.

Select the event and link a project when applicable. Record what actually happened, including the order of sources and whether power changed before a restart. Existing useful examples include idle, startup, settings read, lamp changes, focus, preview and interrupted or completed jobs. Skip unknowns. No live job is required to save a bundle.

Machine details are optional. Review them and the file list before consenting to save locally. Complete files can include artwork, authentication traffic, calibration and identifiers. Saving the archive does not upload it. The ordinary report is separate. Limits are 24 files, 32 MiB total, 16 MiB per PCAP, 2 MiB per other file and 15 MiB compressed. The interactive short-session analyzer retains its own smaller limits.

The JSON archive uses archive.version 1. Each archive.files entry includes the original byte count and SHA-256, with gzipBase64 holding the complete compressed file. Verify the decompressed length and hash before analysis. Event labels are owner observations. The USB summaries neither configure a machine nor establish its capabilities.
