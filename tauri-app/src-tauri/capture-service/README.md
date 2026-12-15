# Windows USB recording

## Owner experience

1. Use the normal signed Windows installer. In the onboarding wizard scan one USB laser, then open the evidence step.
2. Choose **Enable Laser Discovery**. BeamBench checks USBPcap and the current enrollment. If necessary, Windows Package Manager opens the USBPcap installer. Keep the standard Program Files location.
3. Approve the vendor installer and the Windows service prompt as needed. If asked to restart, save your work, restart Windows, reopen BeamBench and scan the laser again.
4. When the wizard confirms the device is enabled, choose a recording. Setup never starts a recording or runs a laser job.

**Update Laser Discovery** appears when a newer signed build recognizes the existing account and device. Close the older wizard first. A Windows prompt is required to change the protected files. Unrelated accounts, changed devices and damaged installations are left alone. File import remains available.

## Installation and verification

The app checks the local setup signature and compares the publisher to the signed desktop before invoking it. A missing or unsigned component cannot run setup through the wizard. The service retains the original protected client path and pinned hash. During an approved recording the main desktop uses that copy as a same-user subprocess. The protected client checks that the receiving process runs the same desktop bytes before requesting a bounded session. No general command channel, startup recording or automatic submission is added.

WinGet uses the exact desowin.USBPcap version 1.5.4.0 from the winget source. Windows App Installer, network access for a missing driver, the vendor installer steps and Windows elevation remain external prerequisites. The verified executable hash is checked again after installation.

## Limits

Only one Windows account and one USB device instance are enrolled at a time.
A USB port or device change may change the instance. To change enrollment,
remove and reinstall. The match is a Windows instance check, not proof of
physical identity. Rejecting a mismatched client, device or binary is expected.
The installed service does not run at login. Windows starts it on demand.
It exits at session end or timeout. No capture is stored by the service.
The wizard keeps received data for review. Exported bundles are private.
The capture window starts when the helper launches, up to 120 seconds,
2 MiB of capture data. Stop ends the recording only, not a manufacturer job.

## Troubleshooting codes

1  Installed client path or identity
2  Client image hash
3  USBPcap version
4  Initial USB mapping
5  Recorder startup
6  Packet bounds or mapping
7  No complete supported USB transfers
8  Final USB mapping
The regular desktop routes a matching build through the protected copy.
Without a matching enrollment the older per-recording approval path remains
available. A rejected service recording never retries automatically.
