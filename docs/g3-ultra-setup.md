# Using a G3 Ultra with Beam Bench on Windows

## Setup and backups

1. Close the other controller app before using Beam Bench over USB. Retain the working Windows USB driver. Open **Set up galvo laser** for the intended device.
2. Use **Read from the laser** to get a fresh draft even if a local settings folder was detected. Check the lens field, corrections, camera, height table, lift and input/output assignments. The draft is separate from your saved profile.
3. Expand **Advanced laser parameters**. Check each source separately. Lens offsets use X then Y in millimetres. The two MO times are opening and closing in microseconds. The curve is a series of stored percentage values. A blank field or an unresolved item does not establish a hardware limit.
4. **Back up settings from the laser to this computer** starts a fresh read after you choose a destination. It writes the files the board returns into a new Beam-Bench-galvo folder and verifies each copy. Keep the folder private. The number of files varies by board. This backup excludes jobs, presets on your PC and firmware.
5. To reopen a backup, use **Choose folder** and select the folder containing config, not the config subfolder. Review the draft before adding the machine. This does not restore the controller or replace your previous profile.

## Where the controls are

| Task | Beam Bench | Difference to check |
|---|---|---|
| Area and correction | Galvo setup shows each imported field, X/Y offsets, rotation, mirror settings and correction fingerprint. | Inspect the source-specific values in the draft. No new nine-point calibration writer. |
| Laser | Source limits in device settings. Power, frequency and pulse width in layer settings. | The inspector shows the imported source data. It does not rewrite the board's power curves or verify permitted frequency and pulse combinations. |
| Ports | Setup shows the door input and source output. The Laser panel has board checks. | No reassignment of external start, autofocus, auxiliary or safety signals. |
| Indicator | Framing has rectangle, hull and contour options. Camera work light has separate brightness presets and Apply on G3 profiles with a selector. | The camera lamp is separate from the positioning pointer. On uses 23. Off and thirteen measured nonzero levels are available. No new pointer calibration controls. |
| Height | Lift and autofocus on the Laser panel use the imported calibration. | No new absolute travel, limit tests or visual height calibration routine. |
| Timing | Sub-layer timing controls include jump speed and settling, laser on/off and corner delay. | The direct BSL encoder does not apply the separate scanner mark-end field. Timing options from another controller may have a different meaning. |
| Materials | Use Beam Bench's material library and material tests. | Attaching a factory project for analysis does not import its artwork or convert its presets. |
| Parameter | Read from USB, inspect, back up, reopen a folder, save a local machine profile. | No board writes or factory reset. |
| Other equipment | Existing camera, positioning and rotary features have their own controls. | Fan, purifier, slide, embossing, source changes within a job and rapid restart are not verified by this update. Keep the vendor software available for remaining tasks. |

## Private evidence for other machines

On the wizard review screen expand **Private USB archive on this computer**. Select existing single-device classic USB PCAP files from USBPcap or usbmon. Use the separate pickers for test projects and supported board files. You can make multiple selections from different subfolders. Select one machine per archive.

Select the event and link a project when applicable. Record what actually happened, including the order of sources and whether power changed before a restart. Existing useful examples include idle, startup, settings read, lamp changes, focus, preview and interrupted or completed jobs. Skip unknowns. No live job is required to save a bundle.

Machine details are optional. Review them and the file list before consenting to save locally. Complete files can include artwork, authentication traffic, calibration and identifiers. Saving the archive does not upload it. The ordinary report is separate. Limits are 24 files, 32 MiB total, 16 MiB per PCAP, 2 MiB per other file and 15 MiB compressed. The interactive short-session analyzer retains its own smaller limits.

The JSON archive uses archive.version 1. Each archive.files entry includes the original byte count and SHA-256, with gzipBase64 holding the complete compressed file. Verify the decompressed length and hash before analysis. Event labels are owner observations. The USB summaries neither configure a machine nor establish its capabilities.
