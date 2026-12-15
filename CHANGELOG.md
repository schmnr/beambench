# Changelog

## Unreleased

- Keep hubs and video devices out of automatic single-controller selection. Allow blind discovery before the scan and omit catalogue hints from blind reports and offline replay.
- Clarify which laser data is sent to support and isolate the Windows signature check from incompatible PowerShell modules.

- Add guided laser discovery on Windows with optional USB recording, a device-specific capture service, local evidence review and offline driver development reports.
- Let owners opt in to reviewed experimental driver diagnostics and compare labeled settings across recordings.

- Serial numbers can now step by themselves. Tools > Personalize Text has an
  "Advance after each completed job" tick box for Serial number and CSV
  text. The canvas and preview always show the value the next Start
  engraves, and the Laser panel shows it as "Next". The number steps only
  when a job runs to the end, and only for a text that was part of that job:
  a stopped or failed job, an Emergency Stop, a frame, or a selected-only job
  that left the text out keep the number. A stopped job that is finished
  with Continue steps it once. To set the number or go back after a spoiled
  part, type it into Next number in the same dialog. Undo never brings back
  a number that was already used. When a number grows by a digit the text
  keeps its alignment: left-aligned text grows to the right, centred text
  stays centred and right-aligned text keeps its right edge. Turning the
  tick box on for the first time also switches Count parts on.
- A serial number set to advance through the local API used to step when a
  job started. It now steps when the job completes, so the first part gets
  the start value.
- Editing a serial, date or CSV text on the canvas or in Text Properties
  keeps its setup as long as the field, for example {Serial}, is still in
  the text. It used to turn into plain text.
- In Personalize Text, Apply stays available for a CSV text after its row
  has moved on. The row range is now checked for Create copies only.
- The Laser panel has a Count parts switch for production work. Switched
  on, it shows how many parts are done, a Parts wanted box and a Reset
  button, and the Start button names the next part, for example "Start part
  4 of 20". A part counts only when its job runs to the end: a stopped or
  failed job, an Emergency Stop, a frame and a generated test do not count,
  and a stopped job that is finished with Continue counts once. Reaching the
  number wanted shows a notice and blocks nothing. The count is saved in the
  project and is not changed by undo. It works on every laser. Left off,
  projects and jobs are exactly as before.
